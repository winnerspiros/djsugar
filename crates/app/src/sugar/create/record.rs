//! Recording sound into Create: from a microphone or an interface's channels, or all that plays, heard back while
//! it is played; onto the song in time with it, punched in and out or a take each time round the loop; or into the
//! audio editor or a new channel.

use std::path::PathBuf;

use djsugar_engine::capture::{Line, Pick};
use djsugar_studio::{Sample, TempoMap};
use sugar_layout::Rect;
use sugar_ui::Painter;

use super::edit::punch::{Over, Times, Way};
use super::edit::{Session, row};
use super::edit::{Slot, away, taken};
use super::kit::{self, Look, TOUCH};
use super::mixer::arm::Arm;
use super::{Cr, Create, Grid, SONG, hit, say};
use crate::create::render::{self, TICK};
use crate::create::sound::Edit;
use crate::create::takes::Stack;
use crate::create::{Clip, Insert, Kind, Project, STEP, Sound};
use crate::state::{State, Target};
use crate::sugar::fade;

pub mod booth;
pub mod lanes;
mod safe;
mod strips;
mod tape;

use booth::{Beat, Chain, Hear, When};
use tape::{BEFORE, Input, Pass, Tape, apart, delay, passes};

/// What a press on the recorder touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rc {
    /// The recorder under the song, opened and shut.
    Open,
    /// Records onto the song, or ends the take.
    Take,
    /// The list of inputs, and one of them picked.
    Inputs,
    Input(u16),
    /// The list of strips to render into the editor.
    Bounce,
    /// The device's channels, the next pick of them.
    Channels,
    /// Hears the input back: not, always, or only while it is kept.
    Hear,
    /// The list of strips to hear the input through, and one picked: 0 for none.
    Throughs,
    Through(u16),
    Gain(i8),
    PunchIn,
    PunchOut,
    /// Bars played before the punch in.
    Lead(i8),
    /// Goes round the loop region, or the part picked in the editor, a take each time.
    Loop,
    /// Whether a take in the editor goes in between, in place of what is there, or on top.
    Way,
    /// Whether a take in the editor begins with the first sound that comes.
    Wait,
    /// Milliseconds a take is moved earlier.
    Nudge(i8),
    /// Plays a sound and listens for it, to know how late the input comes.
    Measure,
    /// What came in before Record was pressed, into the editor.
    Catch,
    /// The take the app closed on, into the editor.
    Lost,
    /// The chosen clip's takes in lanes under the song, opened and shut, and what is done in them.
    Takes,
    Lane(lanes::Ln),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum List {
    Inputs,
    Strips,
    Through,
}

/// Where a take goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dest {
    /// The song, over the clip chosen when it began.
    Song(Option<usize>),
    Channel,
    Editor,
}

/// The song's steps in the studio's frames, as it was built for the take.
#[derive(Debug)]
struct Clock {
    map: TempoMap,
    /// The same tempo from the song's own start, which a clip counts its seconds by.
    song: TempoMap,
    /// The song's step the studio starts at, after its count-in.
    start: u32,
    lead: u32,
}

impl Clock {
    fn new(p: &Project, start: u32, lead: u32, rate: f32) -> Clock {
        let mut map = render::tempo_map(p, i64::from(lead) - i64::from(start));
        map.prepare(f64::from(rate));
        Clock { map, song: render::tempo_map(p, 0), start, lead }
    }

    fn frame(&self, step: f64) -> f64 {
        let ticks = (step - f64::from(self.start) + f64::from(self.lead)) * f64::from(STEP) * TICK as f64;
        self.map.sample_at(ticks.max(0.0))
    }

    /// Seconds of the song between two of its steps.
    fn between(&self, a: f64, b: f64) -> f64 {
        let at = |s: f64| self.song.sample_at((s * f64::from(STEP) * TICK as f64).max(0.0));
        (at(b) - at(a)) / self.song.rate()
    }

    fn step(&self, frame: f64) -> f64 {
        self.map.tick_at(frame) / (f64::from(STEP) * TICK as f64) - f64::from(self.lead) + f64::from(self.start)
    }
}

/// What of a strip the input is heard through: to run it anew when it changes.
#[derive(Clone, Debug, PartialEq)]
struct Runs {
    inserts: Vec<Insert>,
    volume: f32,
    pan: f32,
}

#[derive(Debug)]
struct Taking {
    dest: Dest,
    clock: Clock,
    /// The steps kept: from the punch in, to the punch out.
    kept: (f64, f64),
    /// The steps the studio goes round in.
    round: (u32, u32),
    beats: Vec<Beat>,
    /// Whether the song has been heard to play since it began, so its stop ends the take.
    ran: bool,
    /// The song as it was, and as it plays meanwhile: the clip the take goes into silent where it is kept.
    quiet: Option<Box<(Project, Project)>>,
    /// The editor's sound, when it is recorded over.
    over: Option<Box<Over>>,
    /// Where it is written as it comes.
    safe: Option<PathBuf>,
    /// The performance it goes into, by the clip chosen when it began.
    into: Option<(usize, Stack)>,
}

/// Files of one input's takes, the step they start at and the steps they play.
type Ready = (Vec<PathBuf>, u32, (u32, u32));

/// A take that has ended and is being written.
#[derive(Debug)]
struct Keeping {
    /// The performance it goes into, by one of its clips.
    into: Option<(usize, Stack)>,
    /// It becomes a channel, not a clip of the song.
    channel: Option<String>,
    /// Where it lies until then.
    safe: Option<PathBuf>,
    slot: Slot<Result<Vec<Ready>, String>>,
}

/// When the input is heard back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Hearing {
    #[default]
    Off,
    On,
    /// While it is kept, and while nothing plays: what was there is heard up to the punch in, and after it.
    Auto,
}

impl Hearing {
    fn next(self) -> Hearing {
        match self {
            Hearing::Off => Hearing::On,
            Hearing::On => Hearing::Auto,
            Hearing::Auto => Hearing::Off,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Hearing::Off => "Hear off",
            Hearing::On => "Hear on",
            Hearing::Auto => "Hear in punch",
        }
    }
}

/// Steps the song may run on past its end while recording: half an hour at 120.
const ON: u32 = 14_400;
/// The level's strip over the recorder's buttons.
const METER: f32 = 6.0;
/// The most inputs recorded at once, each to a track of its own.
const LANES: usize = 8;
/// A song this high has room for the recorder and the takes at once.
const BOTH: f32 = 560.0;
/// How long a probe is listened for.
const PROBED: std::time::Duration = std::time::Duration::from_millis(1_300);
/// An input that never gets over this has nothing in it: 60 dB under full.
const SILENT: f32 = 1e-3;
/// The most bars played before a punch in.
const LEADS: i32 = 8;
/// The least of a pass worth a take, in steps.
const LEAST: f64 = 2.0;

pub struct Recorder {
    pub open: bool,
    /// The list open over the song: the inputs, or the strips.
    list: Option<List>,
    /// The inputs offered, by name; the last is all that plays.
    inputs: Vec<String>,
    input: usize,
    /// The ways its channels can be taken: a pair, one, or each on its own at once; and the one chosen.
    picks: Vec<Vec<Pick>>,
    pick: usize,
    /// Decibels.
    gain: f32,
    hear: Hearing,
    /// The strip it is heard through and its takes go to, and what of it is running.
    through: Option<usize>,
    runs: Option<Runs>,
    punch: (bool, bool),
    /// Bars played before the punch in; 0 plays from the cursor.
    lead: i32,
    way: Way,
    wait: bool,
    looped: bool,
    /// Milliseconds.
    nudge: i32,
    tape: Option<Tape>,
    /// The main mix's feed while nothing records it.
    mix: Option<djsugar_engine::MasterFeed>,
    taking: Option<Taking>,
    keeping: Option<Keeping>,
    /// The armed strips being kept, and those on their way to the song.
    rolling: Option<strips::Rolling>,
    writing: Option<strips::Writing>,
    ended: Ended,
    /// The strip the input is played into inside the studio, by its id, while one is armed for it.
    within: Option<u16>,
    /// A take that never got to be kept.
    lost: Option<PathBuf>,
    /// The probe being listened for, and since when.
    probing: Option<(Vec<f32>, std::time::Instant)>,
    /// Milliseconds each input was measured to come late, by its name.
    late: Vec<(String, f64)>,
    level: f32,
    columns: Vec<f32>,
    pub lanes: lanes::Lanes,
    /// The song has no room for the recorder and the takes at once.
    low: bool,
    /// The song as it was, with the clip chosen, and as it is heard with one take alone.
    alone: Option<Box<Alone>>,
}

/// What one take heard alone was made from: the song, the clip and the take; and the song it made.
type Alone = ((Project, Option<usize>, Option<usize>), Option<Project>);

impl Default for Recorder {
    fn default() -> Self {
        Recorder {
            open: false,
            list: None,
            inputs: Vec::new(),
            input: 0,
            picks: Vec::new(),
            pick: 0,
            gain: 0.0,
            hear: Hearing::Off,
            through: None,
            runs: None,
            punch: (false, false),
            lead: 1,
            way: Way::Insert,
            wait: false,
            looped: false,
            nudge: 0,
            tape: None,
            mix: None,
            taking: None,
            keeping: None,
            rolling: None,
            writing: None,
            ended: Ended::default(),
            within: None,
            lost: None,
            probing: None,
            late: Vec::new(),
            level: 0.0,
            columns: Vec::new(),
            lanes: lanes::Lanes::default(),
            low: false,
            alone: None,
        }
    }
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("recorder")
    }
}

/// Where the recorder's ways are kept between runs.
fn file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create-record.txt"))
}

const ALL_THAT_PLAYS: &str = "All that plays";

impl Recorder {
    pub fn recording(&self) -> bool {
        self.taking.is_some()
    }

    pub fn shut_list(&mut self) {
        self.list = None;
    }

    pub fn busy(&self) -> bool {
        self.tape.is_some()
            || self.keeping.is_some()
            || self.strips_roll()
            || self.writing.is_some()
            || self.lanes.busy()
    }

    /// Whether armed strips are being kept.
    pub fn strips_roll(&self) -> bool {
        self.rolling.is_some()
    }

    fn find_lost(&mut self) {
        let dir = crate::create::projects_dir().map(|d| d.join("takes"));
        let left = || dir.and_then(|d| safe::left(&d));
        self.lost = self.lost.take().filter(|p| p.exists()).or_else(left);
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    pub fn seconds(&self) -> f32 {
        let kept = self.rolling.as_ref().map_or(0.0, strips::Rolling::seconds);
        self.tape.as_ref().filter(|_| self.recording()).map_or(kept, Tape::seconds)
    }

    /// What the button that ends the take says.
    pub fn stop(&self) -> String {
        if self.tape.as_ref().is_some_and(Tape::is_waiting) {
            return "Waiting".into();
        }
        format!("Stop {:.1}s", self.seconds())
    }

    /// The inputs there are now, the one used last still picked.
    pub fn look(&mut self) {
        self.find_lost();
        let first = self.inputs.is_empty();
        let was = self.inputs.get(self.input).cloned();
        self.inputs = djsugar_engine::karaoke::voice::microphones();
        self.inputs.push(ALL_THAT_PLAYS.into());
        let kept = if first { self.load() } else { was };
        let wanted = kept.or_else(|| crate::settings::mic_device().filter(|d| !d.is_empty()));
        self.input = wanted.and_then(|w| self.inputs.iter().position(|i| *i == w)).unwrap_or(0);
    }

    /// Reads the ways kept; the input's name.
    fn load(&mut self) -> Option<String> {
        let text = std::fs::read_to_string(file()?).ok()?;
        let of = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('='));
        let n = |k: &str| of(k).and_then(|v| v.parse::<i32>().ok());
        self.gain = n("gain").unwrap_or(0).clamp(-24, 36) as f32;
        self.nudge = n("nudge").unwrap_or(0).clamp(-500, 500);
        self.way = Way::ALL.into_iter().find(|w| of("way") == Some(w.1)).map_or(Way::Insert, |w| w.0);
        self.lead = n("lead").unwrap_or(1).clamp(0, LEADS);
        self.wait = n("wait") == Some(1);
        let late = text.lines().filter_map(|l| l.strip_prefix("late=")?.split_once(' '));
        self.late = late.filter_map(|(ms, name)| Some((name.to_owned(), ms.parse().ok()?))).collect();
        of("input").map(str::to_owned)
    }

    fn save(&self) {
        let name = self.inputs.get(self.input).map_or("", String::as_str);
        let (gain, nudge, lead, way) = (self.gain, self.nudge, self.lead, self.way.label());
        let mut text = format!(
            "input={name}\ngain={gain:.0}\nnudge={nudge}\nlead={lead}\nway={way}\nwait={}\n",
            u8::from(self.wait)
        );
        for (name, ms) in &self.late {
            text += &format!("late={ms:.2} {name}\n");
        }
        if let Some(f) = file() {
            let _ = std::fs::write(f, text);
        }
    }

    /// Milliseconds this input was measured to come late.
    fn measured(&self) -> Option<f64> {
        self.late_of(self.inputs.get(self.input)?)
    }

    /// The inputs offered and the one picked.
    pub fn inputs(&self) -> (Vec<String>, usize) {
        (self.inputs.clone(), self.input)
    }

    /// Milliseconds the input called `name` was measured to come late.
    pub fn late_of(&self, name: &str) -> Option<f64> {
        self.late.iter().find(|l| l.0 == name).map(|l| l.1)
    }

    #[cfg(test)]
    pub fn offer(&mut self, names: &[&str]) {
        self.inputs = names.iter().copied().chain([ALL_THAT_PLAYS]).map(str::to_owned).collect();
    }

    fn all_that_plays(&self) -> bool {
        self.input + 1 == self.inputs.len()
    }

    /// The span of steps to play while recording onto the song, in place of the song's own.
    pub fn span(&self) -> Option<(u32, u32)> {
        self.taking.as_ref().filter(|t| matches!(t.dest, Dest::Song(_))).map(|t| t.round)
    }

    /// Whether a take is being recorded over the editor's sound.
    pub fn over(&self) -> bool {
        self.taking.as_ref().is_some_and(|t| t.over.is_some())
    }

    /// The editor's frame that `at` is, of what plays beside a take or of the sound itself.
    pub fn placed(&self, at: Option<usize>) -> Option<usize> {
        match self.taking.as_ref().and_then(|t| t.over.as_deref()) {
            Some(o) => at.and_then(|at| o.place(at)),
            None => at,
        }
    }

    /// The project to play, with clip `chosen`: `p`, but for what a take is recorded over, or a take heard alone.
    pub fn heard<'a>(&'a mut self, p: &'a Project, chosen: Option<usize>) -> &'a Project {
        if self.lanes.alone.is_none() || !self.lanes.open {
            self.alone = None;
        }
        let Some(t) = &mut self.taking else {
            let take = self.lanes.alone.filter(|_| self.lanes.open);
            if take.is_none() {
                return p;
            }
            if self.alone.as_ref().is_none_or(|a| (a.0.1, a.0.2) != (chosen, take) || a.0.0 != *p) {
                self.alone = Some(Box::new(((p.clone(), chosen, take), self.lanes.solo(p, chosen))));
            }
            return self.alone.as_ref().and_then(|a| a.1.as_ref()).unwrap_or(p);
        };
        let Some(i) = t.into.as_ref().and_then(|(i, s)| still(p, *i, s)) else { return p };
        if t.quiet.as_ref().is_none_or(|q| q.0 != *p) {
            t.quiet = without(p, i, t.kept).map(|q| Box::new((p.clone(), q)));
        }
        t.quiet.as_ref().map_or(p, |q| &q.1)
    }

    fn close(&mut self) {
        self.probing = None;
        if let Some(t) = self.tape.take() {
            self.mix = t.close().or(self.mix.take());
        }
    }
}

/// The recorder under a view: its buttons, where they stand, how high it is and the room left over it.
pub struct Strip {
    pub room: Rect,
    h: f32,
    items: Vec<row::Item<'static>>,
    places: Vec<Rect>,
}

/// How the takes of one recording lie on the song: the step their files start at, the steps kept, and each pass's
/// sound from that step on, at `rate`.
#[derive(Debug, PartialEq)]
struct Laid {
    origin: u32,
    span: (u32, u32),
    takes: Vec<Sample>,
}

/// A part of a pass, from and to in the studio's frames.
type Cut = (f64, f64, Pass);

/// The parts of the passes `all` inside the steps `kept`, and the steps they cover; none when there is nothing worth
/// keeping.
fn parts(all: &[Pass], clock: &Clock, kept: (f64, f64)) -> Option<(Vec<Cut>, (u32, u32))> {
    let (lo, hi) = (clock.frame(kept.0), if kept.1.is_finite() { clock.frame(kept.1) } else { f64::MAX });
    let cut: Vec<Cut> = all
        .iter()
        .map(|p| ((p.from as f64).max(lo), (p.to as f64).min(hi), *p))
        .filter(|(a, b, _)| b > a && clock.step(*b) - clock.step(*a) >= LEAST)
        .collect();
    let from = cut.iter().map(|c| clock.step(c.0)).fold(f64::MAX, f64::min);
    let to = cut.iter().map(|c| clock.step(c.1)).fold(0.0, f64::max);
    (!cut.is_empty()).then(|| (cut, ((from + 0.01).floor() as u32, (to - 0.01).ceil() as u32)))
}

/// Cuts the passes out of what was recorded: `x`, whose first frame the input counted as `first`. Files start at
/// `origin`, which is the step the kept span starts in when there is none.
fn lay(
    (x, first, rate): (&[[f32; 2]], u64, u32),
    all: &[Pass],
    clock: &Clock,
    kept: (f64, f64),
    origin: Option<u32>,
) -> Option<Laid> {
    let (cut, span) = parts(all, clock, kept)?;
    let (rate, out) = (f64::from(rate), clock.map.rate());
    let origin = origin.unwrap_or(span.0);
    let takes = cut.iter().map(|&(a, b, p)| {
        // Silence up to where the pass starts, as a clip counts its seconds, then the sound as it came.
        let ahead = (clock.between(f64::from(origin), clock.step(a)) * rate).round() as i64;
        let n = ((b - a) / out * rate).round() as i64;
        let at = (p.input + (a - p.from as f64) / out * rate).round() as i64 - first as i64;
        let mut s = super::edit::doc::silence(rate as f32, (ahead + n).max(0) as usize);
        // Up over 3 ms and down again, so a punch never clicks.
        let ramp = (rate * 0.003) as i64;
        for i in (-ahead).max(0)..n {
            let Some(f) = usize::try_from(at + i).ok().and_then(|k| x.get(k)) else { continue };
            let g = ((i + 1).min(n - i) as f32 / ramp as f32).min(1.0);
            let k = (ahead + i) as usize;
            (s.left[k], s.right[k]) = (f[0] * g, f[1] * g);
        }
        s
    });
    Some(Laid { origin, span, takes: takes.collect() })
}

/// Several inputs as one sound.
fn together(lanes: &[Vec<[f32; 2]>]) -> Vec<[f32; 2]> {
    let n = lanes.iter().map(Vec::len).min().unwrap_or(0);
    let sum = |i: usize| lanes.iter().fold([0.0f32; 2], |a, x| [a[0] + x[i][0], a[1] + x[i][1]]);
    (0..n).map(sum).collect()
}

/// The takes `files` (which start at `origin`) put on the song over `span`: into the performance clip `on` is of,
/// cut there so the rest of it plays on as it did, or as a clip of their own on a track with room. The last take
/// plays, the others wait behind it. Gives the clip.
fn put(p: &mut Project, on: Option<usize>, files: Vec<PathBuf>, origin: u32, (from, to): (u32, u32)) -> usize {
    if let Some((i, s)) = on.and_then(|i| Some((i, p.stack(i)?))) {
        return p.add_takes(i, &s, files, (from * STEP, to * STEP));
    }
    let Some(last) = files.last().cloned() else { return 0 };
    let free = |t: &usize| p.clips.iter().all(|c| c.track != *t || c.at >= to || c.at + c.len <= from);
    let track = (0..).find(free).unwrap_or_default();
    let mut c = Clip::new(track, from, to - from, Kind::Audio(last));
    c.offset = from - origin;
    c.takes = files;
    p.clips.push(c);
    p.clips.len() - 1
}

/// Where the performance `s` that clip `i` was of is now; none when it is gone.
fn still(p: &Project, i: usize, s: &Stack) -> Option<usize> {
    let same = |k: &usize| p.stack(*k).is_some_and(|n| (n.track, n.origin, &n.takes) == (s.track, s.origin, &s.takes));
    Some(i).filter(same).or_else(|| (0..p.clips.len()).find(same))
}

/// The performance clip `i` is of, when takes from step `from` can go into it: played at the pitch and speed it was
/// recorded, from a step of the song, and not over yet.
fn takes_into(p: &Project, i: usize, from: u32) -> Option<Stack> {
    let s = p.stack(i)?;
    let plain = (p.clips[i].speed, p.clips[i].pitch) == (1.0, 0.0) && s.origin.is_multiple_of(STEP);
    Some(s).filter(|s| plain && (s.from..s.to).contains(&(from * STEP)))
}

/// `p` with the performance clip `i` is of silent over the steps `kept`, which its new take plays in place of; none
/// when the take will not go into it.
fn without(p: &Project, i: usize, kept: (f64, f64)) -> Option<Project> {
    let s = takes_into(p, i, kept.0 as u32)?;
    let mut p = p.clone();
    p.hush(&s, (kept.0 as u32 * STEP, (kept.1 * f64::from(STEP)).min(f64::from(u32::MAX)) as u32));
    Some(p)
}

/// What came of the input in a take onto the song.
#[derive(Debug)]
enum Came {
    /// The most takes of an input there are, and the inputs with something in them.
    Kept(usize, usize),
    /// It could not be written, and why: it waits as the lost take.
    Lost(String),
    /// Nothing to keep, and why.
    Nothing(&'static str),
}

/// What came of a take so far. Its strips and its input are written apart, and told of in one go: the screen holds one
/// message.
#[derive(Debug, Default)]
struct Ended {
    strips: Option<strips::Came>,
    input: Option<Came>,
    /// The history as it was once the first of them was on the song: the other is of the same edit.
    edit: Option<u64>,
}

/// All that is said as a take ends: what is lost, why first as a phone cuts the end off, then what is on the song.
fn told(e: &Ended) -> String {
    let count = |n: usize| if n == 1 { "a strip's take".to_owned() } else { format!("{n} strips' takes") };
    let mut out = Vec::new();
    if let Some((n, why)) = e.strips.as_ref().and_then(|x| x.lost.as_ref()) {
        out.push(format!("{why}: {} {} lost", count(*n), if *n == 1 { "is" } else { "are" }));
    }
    match &e.input {
        // Both for one reason, it is said once.
        Some(Came::Lost(why)) if e.strips.as_ref().and_then(|x| x.lost.as_ref()).is_some_and(|l| l.1 == *why) => {
            out.push("Lost take opens what came in".into());
        }
        Some(Came::Lost(why)) => out.push(format!("{why}. Lost take opens what was recorded")),
        Some(Came::Nothing(why)) => out.push((*why).to_owned()),
        _ => {}
    }
    out.extend(e.strips.as_ref().and_then(|x| x.note.clone()));
    let whole = out.is_empty();
    out.extend(match (e.strips.as_ref().map_or(0, |x| x.laid), &e.input) {
        (0, Some(Came::Kept(n @ 2.., _))) => Some(format!("{n} takes: sweep across one to use it there")),
        (0, Some(Came::Kept(_, n @ 2..))) => Some(format!("{n} inputs are on the song, each on its own track")),
        (0, Some(Came::Kept(..))) => Some("The take is on the song".into()),
        (0, _) => None,
        (n, Some(Came::Kept(takes, inputs))) => {
            let input = match (takes, inputs) {
                (2.., _) => format!("{takes} of the input: sweep across one to use it there"),
                (_, 2..) => format!("{inputs} inputs'"),
                _ => "the input's".into(),
            };
            Some(format!("On the song: {} and {input}", count(n)))
        }
        (1, _) if whole => Some("The strip is on the song as sound: mute what played it to hear the take alone".into()),
        (n, _) if whole => {
            Some(format!("{n} strips are on the song as sound: mute what played them to hear the takes"))
        }
        (n, _) => Some(format!("On the song: {}", count(n))),
    });
    if out.is_empty() { "The armed strips played nothing".into() } else { out.join(". ") }
}

/// Writes `take` at `path`; told on one line of a phone's screen, so why it could not be, not where nor by what number.
fn write_take(path: &std::path::Path, take: &Sample) -> Result<(), String> {
    use std::io::ErrorKind as K;
    // In words of its own: a system's own differ from one to the next, and may be long.
    super::sound::write_sound(path, take).map_err(|e| match e.kind() {
        K::NotFound => "Its folder is gone".to_owned(),
        K::PermissionDenied | K::ReadOnlyFilesystem => "Not allowed to write there".to_owned(),
        K::StorageFull | K::QuotaExceeded => "No space".to_owned(),
        _ => e.to_string().split(" (os error").next().unwrap_or_default().to_owned(),
    })
}

/// What a recording's files are named by: its second, and how many came before it in this run, so two in one second
/// never write over each other's takes.
fn fresh() -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    format!("{}.{}", super::sound::stamp(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

impl Create {
    /// Opens the input picked, to see its level and hear it; false when it cannot be.
    fn line_up(&mut self, s: &mut State) -> bool {
        match &self.rec.tape {
            // An input let go for want of anyone looking hears nothing more: it is opened anew.
            Some(t) if t.is_away() => self.line_down(),
            Some(_) => return true,
            None => {}
        }
        if self.rec.inputs.is_empty() {
            self.rec.look();
        }
        let r = &mut self.rec;
        let opened = if r.all_that_plays() {
            let feed = r.mix.take().or_else(|| s.control.as_deref()?.master_feed());
            feed.map(|m| (Input::Mix(m), None)).ok_or_else(|| "The sound is not running".to_owned())
        } else {
            #[cfg(target_os = "android")]
            if !crate::android::mic() {
                say(s, "Allow DJ Sugar to use the microphone, then tap Rec".into());
                return false;
            }
            Line::open(&r.inputs[r.input], r.picks.get(r.pick).map_or(&[][..], |w| w))
                .map(|(l, heard)| (Input::Line(l), Some(heard)))
        };
        let made = opened.and_then(|(input, heard)| Ok((Tape::new(input, s.out_rate)?, heard)));
        match made {
            Ok((tape, heard)) => {
                r.picks = Pick::all(tape.channels).into_iter().map(|p| vec![p]).collect();
                if tape.channels > 1 {
                    r.picks.push((0..tape.channels.min(LANES)).map(Pick::One).collect());
                }
                tape.gain(djsugar_studio::dsp::db_to_gain(r.gain));
                let step = f64::from(tape.rate) / f64::from(s.out_rate.max(1));
                r.tape = Some(tape);
                self.start(s);
                let into = self.armed_for(Arm::In).first().copied();
                if let (Some(desk), Some(live)) = (&mut self.booth, &self.live) {
                    match (into, heard.map(|rx| Hear::new(rx, step))) {
                        (Some(i), Some(h)) => live.play_in(Some((i, desk.within(h)))),
                        (_, h) => desk.hear(h),
                    }
                }
                self.rec.within = into.map(|i| self.project.strips[i].id);
                self.rec.runs = None;
                self.hear_back();
                true
            }
            Err(e) => {
                say(s, e);
                false
            }
        }
    }

    /// The strip the input is heard through and its takes go to: the one armed for it, else the one picked.
    fn goes_through(&self) -> Option<usize> {
        self.armed_for(Arm::In).first().copied().or(self.rec.through).filter(|i| *i < self.project.strips.len())
    }

    /// Whether Play with Record on starts a take of the input: a strip is armed for it.
    pub(super) fn arms_input(&self) -> bool {
        self.recording && !self.launch && !self.rec.recording() && !self.armed_for(Arm::In).is_empty()
    }

    /// The input goes through strip `i` and its takes go there; none for as it is.
    fn hear_through(&mut self, i: Option<usize>) {
        self.desk.armed.retain(|a| a.1 != Arm::In);
        self.rec.through = i;
        self.heard_there(i.is_some());
    }

    /// Picked to be heard through a strip, the input is heard.
    pub(super) fn heard_there(&mut self, through: bool) {
        if through && self.rec.hear == Hearing::Off {
            self.rec.hear = Hearing::On;
        }
        self.hear_back();
    }

    /// An open input is taken up anew when another strip is armed for it, or none any more.
    fn follow_armed(&mut self, s: &mut State) {
        let now = self.armed_for(Arm::In).first().map(|&i| self.project.strips[i].id);
        if self.rec.tape.is_some() && !self.rec.recording() && self.rec.probing.is_none() && self.rec.within != now {
            self.line_down();
            self.line_up(s);
        }
    }

    /// Says what came of a take once its strips and its input are both in.
    fn tell(&mut self, s: &mut State) {
        let r = &mut self.rec;
        let waits = r.keeping.is_some() || r.writing.is_some() || r.rolling.is_some();
        if !waits && (r.ended.strips.is_some() || r.ended.input.is_some()) {
            say(s, told(&std::mem::take(&mut r.ended)));
        }
    }

    /// A step to undo before a take's part goes on the song: one for its strips and its input together.
    fn edit_take(&mut self) {
        if self.rec.ended.edit != Some(self.history.stamp) {
            self.edit();
            self.rec.ended.edit = Some(self.history.stamp);
        }
    }

    /// Keeps what the input is heard through as the strip now is.
    fn strip_heard(&mut self) {
        // Inside the studio it goes through the strip itself.
        let of = |i: usize| {
            self.project.strips.get(i).filter(|_| self.rec.hear != Hearing::Off && self.rec.within.is_none())
        };
        let Some(st) = self.rec.through.and_then(of) else {
            if self.rec.runs.take().is_some()
                && let Some(desk) = &mut self.booth
            {
                desk.through(None);
            }
            return;
        };
        let now = Runs { inserts: st.inserts.to_vec(), volume: st.volume, pan: st.pan };
        if self.rec.runs.as_ref() == Some(&now) {
            return;
        }
        let all: Vec<_> = st.inserts.iter().map(|i| render::effect(&self.project, i)).collect();
        if let Some(desk) = &mut self.booth {
            desk.through(Some(Chain::new(&all, (st.volume, st.pan), desk.rate)));
            self.rec.runs = Some(now);
        }
    }

    fn hear_back(&self) {
        if let Some(desk) = &self.booth {
            let r = &self.rec;
            desk.loudness(if r.hear == Hearing::Off { 0.0 } else { djsugar_studio::dsp::db_to_gain(r.gain) });
            desk.hears(match r.taking.as_ref().filter(|_| r.hear == Hearing::Auto) {
                Some(Taking { dest: Dest::Song(_), clock, kept, .. }) => {
                    When::Song(clock.frame(kept.0) as u64, clock.frame(kept.1.min(f64::from(u32::MAX))) as u64)
                }
                Some(Taking { over: Some(o), .. }) => When::Sound(o.kept().start as u64, o.kept().end as u64),
                _ => When::Always,
            });
        }
    }

    /// Lets the input go when nothing shows or uses it.
    fn line_down(&mut self) {
        if let Some(desk) = &mut self.booth {
            desk.hear(None);
            desk.note(None);
        }
        if let Some(live) = self.live.as_ref().filter(|_| self.rec.within.take().is_some()) {
            live.play_in(None);
        }
        self.rec.close();
    }

    pub(super) fn rec_press(&mut self, s: &mut State, t: Rc) {
        // While a take runs, only what does not change it.
        if self.rec.probing.is_some() && t != Rc::Open {
            return say(s, "Still listening for the sound it played".into());
        }
        let looks = matches!(t, Rc::Hear | Rc::Nudge(_) | Rc::Gain(_) | Rc::Lane(lanes::Ln::More));
        if self.rec.recording() && !looks && t != Rc::Take {
            return say(s, "Stop the take first".into());
        }
        if t == Rc::Lost && !self.ed_leaves(s) {
            return;
        }
        if t == Rc::Take {
            if self.rec.strips_roll() && !self.rec.recording() && !self.editing() {
                // Strips kept by themselves end with the song.
                return self.play(s);
            }
            let to = if self.editing() { Dest::Editor } else { Dest::Song(self.clip) };
            return if self.rec.recording() { self.rec_end(s) } else { self.rec_begin(s, to) };
        }
        let (editing, shown) = (self.editing(), self.lanes_span().is_some());
        let r = &mut self.rec;
        match t {
            Rc::Take => {}
            Rc::Takes => self.lanes_show(s),
            Rc::Lane(t) => self.lanes_press(s, t),
            Rc::Measure => self.measure(s),
            Rc::Lost => match self.rec.lost.take().map(|p| safe::mend(&p)) {
                Some(Ok(path)) => self.ed_open_file("Lost take", path),
                Some(Err(e)) => say(s, e.to_string()),
                None => {}
            },
            Rc::Catch => {
                let Some(t) = &r.tape else {
                    return say(s, "Open the recorder first: it listens while it is open".into());
                };
                let (x, rate) = (t.before(), t.rate as f32);
                if x.len() < rate as usize / 10 || x.iter().all(|f| f[0].abs().max(f[1].abs()) < 1e-4) {
                    return say(s, "Nothing has come in yet".into());
                }
                let (left, right) = x.into_iter().map(|f| (f[0], f[1])).unzip();
                self.rec_kept(s, Dest::Editor, vec![Sample { rate, left, right }], None);
            }
            // On a low screen the takes have the recorder's place, and give it back when it is asked for.
            Rc::Open if !editing && r.low && shown && r.open => r.lanes.open = false,
            Rc::Open => {
                r.lanes.open &= editing || !r.low;
                r.open ^= true;
                r.list = None;
                if r.open {
                    r.look();
                    if r.lost.is_some() {
                        say(s, "A take was never kept: Lost take opens it".into());
                    }
                    self.line_up(s);
                } else {
                    self.line_down();
                }
            }
            Rc::Inputs => {
                r.list = (r.list != Some(List::Inputs)).then_some(List::Inputs);
                r.look();
            }
            Rc::Bounce => r.list = (r.list != Some(List::Strips)).then_some(List::Strips),
            Rc::Input(i) => {
                r.list = None;
                r.input = usize::from(i).min(r.inputs.len().saturating_sub(1));
                (r.picks, r.pick) = (Vec::new(), 0);
                r.save();
                self.line_down();
                self.line_up(s);
            }
            Rc::Channels => {
                r.pick = (r.pick + 1) % r.picks.len().max(1);
                self.line_down();
                self.line_up(s);
            }
            Rc::Hear => {
                r.hear = r.hear.next();
                self.hear_back();
            }
            Rc::Throughs => r.list = (r.list != Some(List::Through)).then_some(List::Through),
            Rc::Through(i) => {
                r.list = None;
                self.hear_through(usize::from(i).checked_sub(1));
            }
            Rc::Gain(by) => {
                r.gain = (r.gain + f32::from(by)).clamp(-24.0, 36.0);
                if let Some(t) = &r.tape {
                    t.gain(djsugar_studio::dsp::db_to_gain(r.gain));
                }
                r.save();
                self.hear_back();
            }
            Rc::PunchIn | Rc::PunchOut | Rc::Loop => {
                match t {
                    Rc::PunchIn => r.punch.0 ^= true,
                    Rc::PunchOut => r.punch.1 ^= true,
                    _ => r.looped ^= true,
                }
                // Punching plays through the region once; going round it, there is nothing to punch.
                if t == Rc::Loop {
                    r.punch = if r.looped { (false, false) } else { r.punch };
                } else {
                    r.looped &= r.punch == (false, false);
                }
                if !editing && self.project.looped.is_none() && (r.looped || r.punch != (false, false)) {
                    say(s, "Drag along the ruler for the part to record".into());
                }
            }
            Rc::Way => {
                r.way = r.way.next();
                r.save();
            }
            Rc::Wait => {
                r.wait ^= true;
                r.save();
            }
            Rc::Lead(by) => {
                r.lead = (r.lead + i32::from(by)).clamp(0, LEADS);
                r.save();
            }
            Rc::Nudge(by) => {
                r.nudge = (r.nudge + i32::from(by)).clamp(-500, 500);
                r.save();
            }
        }
    }

    /// Seconds an input comes after the sound it was played to: as measured through the microphone when it was,
    /// else what the output holds and as much again for the input, with the player's own nudge.
    fn lateness(&self, s: &State) -> f64 {
        let r = &self.rec;
        let nudge = f64::from(r.nudge) / 1000.0;
        if r.all_that_plays() {
            return nudge;
        }
        if let Some(ms) = r.measured() {
            return nudge + ms / 1000.0;
        }
        let of = |group: &str, item: &str| s.control.as_deref().map_or(0.0, |c| c.value(group, item));
        let measured = of("[Master]", "input_latency");
        let held = of("[App]", "output_latency_ms") / 1000.0;
        nudge + if measured > 0.0 { measured } else { held * 2.0 }
    }

    /// Plays a quarter second of noise out of the speakers and listens for it.
    fn measure(&mut self, s: &mut State) {
        if !self.line_up(s) || !self.start(s) {
            return;
        }
        let (Some(desk), Some(tape)) = (&mut self.booth, &self.rec.tape) else { return };
        let probe = djsugar_engine::round_trip::probe(desk.rate as u32);
        tape.keep(None);
        desk.note(Some(tape.came.clone()));
        let pieces = super::edit::doc::whole(Sample::mono(desk.rate, probe.clone()));
        desk.play(&pieces, desk.rate, 0..probe.len(), false);
        self.rec.probing = Some((probe, std::time::Instant::now()));
        say(s, "Listening: keep the speakers up and the room quiet".into());
    }

    /// Once the probe has had time to come back, works out how long it took.
    fn measured(&mut self, s: &mut State) {
        let Some((probe, _)) = self.rec.probing.take_if(|p| p.1.elapsed() > PROBED) else { return };
        let (Some(desk), Some(tape)) = (&mut self.booth, &self.rec.tape) else { return };
        let (x, first) = tape.cut();
        let x = x.first().map_or(&[][..], |x| x);
        let mut beats = Vec::new();
        desk.beats(&mut beats);
        desk.note(None);
        let rates = (f64::from(desk.rate), f64::from(tape.rate));
        let Some(late) = delay(&probe, desk.began(), &beats, (x, first), rates) else {
            return say(s, "The input did not hear it: turn the speakers up, or set Earlier by ear".into());
        };
        let r = &mut self.rec;
        let name = r.inputs.get(r.input).cloned().unwrap_or_default();
        r.late.retain(|l| l.0 != name);
        r.late.push((name, late * 1000.0));
        r.nudge = 0;
        r.save();
        say(s, format!("It comes {:.0} ms late: takes are moved to match", late * 1000.0));
    }

    /// Starts a take. Onto the song, the song plays along from the cursor, or from a bar before the punch in.
    pub(super) fn rec_begin(&mut self, s: &mut State, dest: Dest) {
        if self.rec.keeping.is_some() {
            return say(s, "Still keeping the last take".into());
        }
        if self.rec.probing.is_some() {
            return say(s, "Still listening for the sound it played".into());
        }
        if dest == Dest::Editor && self.ed_working() {
            return say(s, "Still working on the last one".into());
        }
        if !self.line_up(s) || !self.start(s) {
            return;
        }
        let song = matches!(dest, Dest::Song(_));
        let p = &self.project;
        let bar = p.bar_steps().max(1);
        let r = &self.rec;
        // With its takes open, another goes over the same part of the song, unless told where.
        let own = self.lanes_span().filter(|_| r.punch == (false, false) && !(r.looped && p.looped.is_some()));
        let region = own.or(p.looped.filter(|(a, b)| b > a));
        let punch = if own.is_some() && !r.looped { (true, true) } else { r.punch };
        let (from, kept, round) = match region.filter(|_| song) {
            Some((a, b)) if r.looped => (a, (f64::from(a), f64::from(b)), (a, b)),
            Some((a, b)) if punch != (false, false) => {
                let from = match r.lead {
                    _ if !punch.0 => self.cursor.min(b.saturating_sub(1)),
                    0 => self.cursor.min(a),
                    n => p.bar_start(a.saturating_sub(bar * n as u32)),
                };
                let kept = (f64::from(if punch.0 { a } else { from }), if punch.1 { f64::from(b) } else { f64::MAX });
                (from, kept, (from, from + ON))
            }
            _ => (self.cursor, (f64::from(self.cursor), f64::MAX), (self.cursor, self.cursor + ON)),
        };
        if song && region.is_none() && (r.looped || punch != (false, false)) {
            return say(s, "Drag along the ruler for the part to record".into());
        }
        let lead = if song { self.count_steps() } else { 0 };
        let rate = self.booth.as_ref().map_or(48_000.0, |b| b.rate);
        let clock = Clock::new(p, from, lead, rate);
        let (way, bars, looped) = (self.rec.way, self.rec.lead as u32, self.rec.looped);
        let over = (dest == Dest::Editor).then(|| self.ed_over(way, bars, looped)).flatten().map(Box::new);
        let on = if let Dest::Song(on) = dest { on } else { None };
        let into = on.and_then(|i| Some((i, self.project.stack(i)?)));
        self.rec.taking = Some(Taking {
            into,
            dest,
            clock,
            kept,
            round,
            beats: Vec::new(),
            ran: false,
            quiet: None,
            over,
            safe: None,
        });
        if let Some(t) = &self.rec.tape {
            let alone = dest == Dest::Editor && self.rec.way == Way::Insert;
            let safe = super::sound::own_dir("takes").map(|d| safe::place(&d, super::sound::stamp()));
            if let Some(t) = &mut self.rec.taking {
                t.safe.clone_from(&safe);
            }
            if alone && self.rec.wait { t.wait(safe) } else { t.keep(safe) }
        }
        if !song {
            self.hear_back();
            let over = self.rec.taking.as_ref().and_then(|t| t.over.as_deref());
            if let (Some(o), Some(desk), Some(t)) = (over, &mut self.booth, &self.rec.tape) {
                let (pieces, all) = o.guide();
                desk.note(Some(t.came.clone()));
                desk.play(&pieces, o.rate(), all, o.looped());
            }
            return;
        }
        (self.song, self.launch) = (true, false);
        self.strips_keep((from, lead), kept, looped);
        let (what, plan) = (self.what(), self.plan(true));
        if let Some(live) = &mut self.live {
            live.plan(plan);
            live.sync(
                self.rec
                    .heard(super::mixer_auto::played(&mut self.desk.auto, &self.project, self.history.song), self.clip),
                what,
            );
            live.play();
        }
        self.hear_back();
        // After the song's own start, so no note is of where it was before.
        if let (Some(desk), Some(t)) = (&mut self.booth, &self.rec.tape) {
            desk.note(Some(t.came.clone()));
        }
    }

    /// Ends the take and puts it where it goes.
    pub(super) fn rec_end(&mut self, s: &mut State) {
        let Some(mut t) = self.rec.taking.take() else { return };
        self.hear_back();
        let song = matches!(t.dest, Dest::Song(_));
        if song && self.live.as_ref().is_some_and(|l| l.playing()) {
            self.play(s);
        }
        self.strips_end();
        let late = self.lateness(s);
        let Some(tape) = &self.rec.tape else {
            self.rec.lost = t.safe;
            if song {
                self.rec.ended.input = Some(Came::Nothing("The input is gone"));
            }
            return self.tell(s);
        };
        let ((x, first), rate, latest) = (tape.cut(), tape.rate, tape.looked);
        if let Some(desk) = &mut self.booth {
            desk.beats(&mut t.beats);
            desk.note(None);
            if t.over.is_some() {
                desk.stop();
            }
        }
        if !self.rec.open {
            self.line_down();
        }
        // Of several inputs, only those with something in them.
        let loud = |x: &Vec<[f32; 2]>| x.iter().any(|f| f[0].abs().max(f[1].abs()) > SILENT);
        let mut lanes = x;
        if lanes.len() > 1 {
            lanes.retain(loud);
        }
        if lanes.first().is_none_or(|x| x.len() < rate as usize / 10) {
            safe::done(t.safe.as_deref());
            if song {
                self.rec.ended.input = Some(Came::Nothing("Nothing was heard"));
                return self.tell(s);
            }
            return say(s, "Nothing was heard".into());
        }
        if let (Some(over), Some(desk)) = (&t.over, &self.booth) {
            let (out, rate) = (f64::from(desk.rate), f64::from(rate));
            let behind = apart(&t.beats, (out, rate), latest) + late;
            let takes = over.takes((&together(&lanes), first), Times { began: desk.began(), out, rate, behind });
            if takes.is_empty() {
                safe::done(t.safe.as_deref());
                return say(s, "Stopped before the part to record".into());
            }
            return self.ed_put(s, over, &takes, t.safe);
        }
        let Dest::Song(_) = t.dest else {
            // The editor holds one sound: all of them together.
            if t.dest == Dest::Editor && lanes.len() > 1 {
                lanes = vec![together(&lanes)];
            }
            let sample = |x: Vec<[f32; 2]>| {
                let (left, right) = x.into_iter().map(|f| (f[0], f[1])).unzip();
                Sample { rate: rate as f32, left, right }
            };
            return self.rec_kept(s, t.dest, lanes.into_iter().map(sample).collect(), t.safe);
        };
        let out = self.booth.as_ref().map_or(48_000.0, |b| f64::from(b.rate));
        let round = (t.clock.frame(f64::from(t.round.0)) as u64, t.clock.frame(f64::from(t.round.1)).round() as u64);
        let all = passes(&t.beats, (out, f64::from(rate)), late, round, latest);
        let Some((_, span)) = parts(&all, &t.clock, t.kept) else {
            safe::done(t.safe.as_deref());
            self.rec.ended.input = Some(Came::Nothing("The input stopped before the part to record"));
            return self.tell(s);
        };
        let Some(dir) = super::sound::own_dir("takes") else {
            self.rec.lost = t.safe;
            self.rec.ended.input = Some(Came::Lost("No room to keep the take".into()));
            return self.tell(s);
        };
        // The first input goes into the clip chosen, the others on tracks of their own. In a performance every take
        // starts where the first does, so a cut piece can play any of them.
        let on = t.into.as_ref().and_then(|(i, stack)| still(&self.project, *i, stack));
        let into = on.and_then(|i| Some((i, takes_into(&self.project, i, span.0)?)));
        let origin = into.as_ref().map(|(_, stack)| stack.origin / STEP);
        let (stamp, clock, kept) = (fresh(), t.clock, t.kept);
        // Laid in time and written on a thread of its own: minutes of sound take a while.
        let slot = away("create-take", move || {
            let one = |(lane, x): (usize, Vec<[f32; 2]>)| {
                let origin = origin.filter(|_| lane == 0);
                let made = lay((&x, first, rate), &all, &clock, kept, origin).ok_or("Nothing was heard")?;
                drop(x);
                let write = |(k, take): (usize, &Sample)| {
                    let path = dir.join(format!("take-{stamp}-{}-{}.opus", lane + 1, k + 1));
                    write_take(&path, take).map(|()| path)
                };
                let files = made.takes.iter().enumerate().map(write).collect::<Result<Vec<_>, String>>()?;
                Ok((files, made.origin, made.span))
            };
            lanes.into_iter().enumerate().map(one).collect()
        });
        self.section = SONG;
        self.rec.keeping = Some(Keeping { into, channel: None, safe: t.safe, slot });
    }

    /// Puts a take where it goes once it is written.
    fn take_kept(&mut self, s: &mut State) {
        let Some(got) = self.rec.keeping.as_ref().and_then(|k| taken(&k.slot)) else { return };
        let Some(k) = self.rec.keeping.take() else { return };
        let ready = match got {
            Ok(ready) => ready,
            Err(e) => {
                self.rec.lost = k.safe;
                self.rec.ended.input = Some(Came::Lost(e));
                return;
            }
        };
        safe::done(k.safe.as_deref());
        if let Some(name) = k.channel {
            self.edit();
            let files: Vec<PathBuf> = ready.into_iter().flat_map(|r| r.0).collect();
            let n = files.len();
            for (k, path) in files.into_iter().enumerate() {
                let own = if n > 1 { format!("{name} in {}", k + 1) } else { name.clone() };
                self.channel = self.project.add_channel(&own, Sound::Sample(path, Edit::default()));
            }
            return say(s, if n > 1 { format!("{name} is {n} channels") } else { format!("{name} is a channel") });
        }
        self.edit_take();
        // The clip may have been moved or cut meanwhile: then the take is one of its own.
        let into = k.into.and_then(|(i, stack)| still(&self.project, i, &stack));
        let (n, tracks) = (ready.iter().map(|r| r.0.len()).max().unwrap_or(0), ready.len());
        let mut chosen = None;
        for (lane, (files, origin, span)) in ready.into_iter().enumerate() {
            let on = into.filter(|_| lane == 0);
            let i = put(&mut self.project, on, files, origin, span);
            // A take of its own plays through what it was heard through.
            if let Some(strip) = self.goes_through().filter(|_| on.is_none()) {
                strips::aim(&mut self.project, i, strip);
            }
            chosen = chosen.or(Some(i));
        }
        self.choose(chosen.into_iter().collect(), chosen);
        // Several at once are there to be chosen from.
        if self.has_takes() {
            self.rec.lanes.show();
        }
        self.rec.ended.input = Some(Came::Kept(n, tracks));
    }

    /// A take that was not onto the song, given to the editor or to a channel of its own.
    fn rec_kept(&mut self, s: &mut State, dest: Dest, all: Vec<Sample>, safe: Option<PathBuf>) {
        if dest == Dest::Editor {
            all.into_iter().for_each(|x| self.ed_take(s, x));
            return self.ed_safe(safe);
        }
        let Some(dir) = super::sound::own_dir("takes") else {
            self.rec.lost = safe;
            return say(s, "No room to keep the take".into());
        };
        let n = self.project.channels.iter().filter(|c| c.name.starts_with("Take")).count() + 1;
        let stamp = fresh();
        let slot = away("create-take", move || {
            let write = |(k, x): (usize, &Sample)| {
                let path = dir.join(format!("take-{stamp}-{n}-{}.opus", k + 1));
                write_take(&path, x).map(|()| path)
            };
            let files = all.iter().enumerate().map(write).collect::<Result<Vec<_>, String>>()?;
            Ok(vec![(files, 0, (0, 0))])
        });
        self.rec.keeping = Some(Keeping { into: None, channel: Some(format!("Take {n}")), safe, slot });
    }

    /// Another project is open: a take for the last one is not its own, and waits to be found.
    pub(super) fn rec_let_go(&mut self) {
        self.strips_let_go();
        if let Some(k) = self.rec.keeping.take() {
            self.rec.lost = k.safe;
        }
        if let Some(t) = self.rec.taking.take_if(|t| t.dest != Dest::Editor) {
            if let Some(tape) = &self.rec.tape {
                tape.cut();
            }
            if let Some(desk) = &mut self.booth {
                desk.note(None);
            }
            self.rec.lost = t.safe;
            if !self.rec.open {
                self.line_down();
            }
        }
    }

    /// Whether what goes into the editor is being recorded.
    pub(super) fn rec_edits(&self) -> bool {
        self.rec.taking.as_ref().is_some_and(|t| t.dest == Dest::Editor)
    }

    /// The files of takes that are kept elsewhere now are let go.
    pub(super) fn rec_safe_done(files: Vec<PathBuf>) {
        files.iter().for_each(|f| safe::done(Some(f)));
    }

    /// Follows the input and the song while something records; the song stopped, or played past the punch out,
    /// ends the take.
    pub(super) fn rec_tick(&mut self, s: &mut State) {
        // Under a finger the lanes are put back as they were at every move: what is done waits for it.
        if !self.rec.lanes.held() {
            self.lanes_tick(s);
            self.take_kept(s);
            self.strips_tick();
            self.tell(s);
        }
        self.follow_armed(s);
        // Back from another page, the input let go meanwhile is taken up again.
        if self.rec.tape.as_ref().is_some_and(Tape::is_away) {
            self.line_down();
            if self.rec.open {
                self.line_up(s);
            }
        }
        if let Some(t) = &self.rec.tape {
            self.rec.level = (self.rec.level * 0.85).max(t.level());
            if t.is_lost() {
                let name = t.name.clone();
                if self.rec.recording() {
                    self.rec_end(s);
                }
                self.line_down();
                return say(s, format!("{name} went away"));
            }
        }
        self.strip_heard();
        self.measured(s);
        let playing = self.live.as_ref().is_some_and(|l| l.playing());
        let Some(t) = &mut self.rec.taking else { return };
        if let Some(desk) = &mut self.booth {
            desk.beats(&mut t.beats);
            if let (Some(over), Some(b)) = (&t.over, t.beats.last()) {
                let played = b.out as f64 - desk.began() as f64;
                if over.over(played * f64::from(over.rate() / desk.rate)) {
                    return self.rec_end(s);
                }
            }
        }
        if !matches!(t.dest, Dest::Song(_)) {
            return;
        }
        t.ran |= playing;
        let bar = f64::from(self.project.bar_steps());
        let past = !self.rec.looped
            && t.beats.last().is_some_and(|b| b.playing && t.clock.step(b.at as f64) > t.kept.1 + bar * 0.25);
        if (t.ran && !playing) || past {
            self.rec_end(s);
        }
    }

    /// The song in `r`, with the recorder under it while that is open.
    pub(super) fn song(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        // Room for both on a tall screen; on a low one the takes have the recorder's place.
        self.rec.low = r.h < BOTH;
        let lanes = self.lanes_high(r.h);
        let strip = self.rec.open && (lanes.is_none() || !self.rec.low);
        let strip = strip.then(|| self.rec_strip(p, r, false));
        let room = strip.as_ref().map_or(r, |s| s.room);
        let lanes = lanes.and_then(|_| self.lanes_high(room.h));
        let song = Rect::new(room.x, room.y, room.w, room.h - lanes.unwrap_or(0.0));
        self.playlist(p, s, song);
        self.rec_growing(p, self.lanes);
        if let Some(h) = lanes {
            self.lanes_panel(p, s, Rect::new(room.x, song.y + song.h, room.w, h), self.lanes);
        }
        if let Some(strip) = strip {
            self.rec_panel(p, s, strip);
        }
    }

    /// The recorder's buttons laid along the foot of `r`, under the song or the `editor`, and the room left over them.
    pub(super) fn rec_strip(&self, p: &Painter, r: Rect, editor: bool) -> Strip {
        let items = self.rec_items(editor);
        let (places, high) = row::places(p, r.w, &items);
        let h = high + 2.0 * kit::S1 + METER;
        Strip { room: Rect::new(r.x, r.y, r.w, r.h - h), h, items, places }
    }

    pub(super) fn rec_panel(&self, p: &mut Painter, s: &mut State, strip: Strip) {
        let Strip { room, h, items, places } = strip;
        // Over the last row of what is above, which may reach under it.
        p.layer();
        let (x, y, w) = (room.x, room.y + room.h, room.w);
        p.rect(x, y, w, h, 0.0, kit::INK2);
        p.rect(x, y, w, 1.0, 0.0, kit::LINE);
        hit(s, Rect::new(x, y, w, h), Target::Create(Cr::Shield));
        // The level along the top edge, on the ear's scale: 60 dB of it.
        let level = (1.0 + 20.0 * self.rec.level.max(1e-4).log10() / 60.0).clamp(0.0, 1.0);
        let tint = if self.rec.level >= 0.99 { kit::REC } else { kit::PLAY };
        p.rect(x + kit::S2, y + 2.0, w - 2.0 * kit::S2, 3.0, 1.5, kit::INK0);
        p.rect(x + kit::S2, y + 2.0, (w - 2.0 * kit::S2) * level, 3.0, 1.5, tint);
        row::draw(p, s, (x, y + METER + kit::S1), &places, &items);
        match self.rec.list {
            Some(List::Inputs) => {
                let names = self.rec.inputs.iter().map(String::as_str).collect::<Vec<_>>();
                rows(p, s, room, &names, Some(self.rec.input), |i| Cr::Rec(Rc::Input(i as u16)));
            }
            Some(List::Strips) => {
                let names = self.project.strips.iter().map(|s| s.name.as_str()).collect::<Vec<_>>();
                rows(p, s, room, &names, None, |i| Cr::Edit(super::edit::Ed::Bounce(i as u16)));
            }
            Some(List::Through) => {
                let strips = self.project.strips.iter().map(|s| s.name.as_str());
                let names = std::iter::once("As it is").chain(strips).collect::<Vec<_>>();
                let now = self.goes_through().map_or(0, |i| i + 1);
                rows(p, s, room, &names, Some(now), |i| Cr::Rec(Rc::Through(i as u16)));
            }
            None => {}
        }
    }

    /// The take growing over the editor's sound as it is recorded.
    pub(super) fn rec_over(&self, p: &mut Painter, e: &Session) {
        let r = &self.rec;
        let (Some(t), Some(tape), Some(desk)) = (&r.taking, &r.tape, &self.booth) else { return };
        let (Some(over), Some(now), Some(at)) = (&t.over, t.beats.last(), desk.playing()) else { return };
        let rate = f64::from(tape.rate);
        e.growing(p, over, at, |from, per, n| {
            let mut out = Vec::new();
            tape.columns(now.came as f64 - from * rate, per * rate, n, &mut out);
            out
        });
    }

    /// The recorder's buttons as they stand.
    fn rec_items(&self, editor: bool) -> Vec<row::Item<'static>> {
        let c = &self.rec;
        let on = |b: bool, tint: u32| if b { Look::On(tint) } else { Look::Quiet };
        let rec = c.recording() || (c.strips_roll() && !editor);
        let label = match (rec, c.keeping.is_some()) {
            (true, _) => c.stop(),
            (_, true) => "Keeping".into(),
            _ => "Record".into(),
        };
        let name = c.inputs.get(c.input).map_or("Input", String::as_str);
        let name: String = name.chars().take(22).collect();
        let pick = match c.picks.get(c.pick).map(Vec::as_slice) {
            Some([Pick::Two(i)]) => format!("In {}+{}", i + 1, i + 2),
            Some([Pick::One(i)]) => format!("In {}", i + 1),
            Some(all) => format!("In 1 to {}, each", all.len()),
            None => "In".into(),
        };
        let gain = format!("Gain {:+.0}", c.gain);
        let nudge = format!("Earlier {} ms", c.nudge);
        let lead = match c.lead {
            0 if editor => "No lead".into(),
            0 => "Lead from cursor".into(),
            1 => "Lead 1 bar".into(),
            n => format!("Lead {n} bars"),
        };
        let cr = Cr::Rec;
        let mut items = vec![
            row::button(label, if rec { Look::Main(kit::REC) } else { Look::On(kit::REC) }, cr(Rc::Take)),
            row::button(name, on(c.list == Some(List::Inputs), kit::AUDIO), cr(Rc::Inputs)),
        ];
        if c.lost.is_some() && !rec {
            items.insert(1, row::button("Lost take", Look::On(kit::REC), cr(Rc::Lost)));
        }
        if c.picks.len() > 1 && !c.all_that_plays() {
            items.push(row::plain(pick, cr(Rc::Channels)));
        }
        if !c.all_that_plays() {
            items.push(row::button(c.hear.label(), on(c.hear != Hearing::Off, kit::AUDIO), cr(Rc::Hear)));
            let strip = self.goes_through().and_then(|i| self.project.strips.get(i));
            let name = strip.map_or_else(|| "Through".into(), |s| s.name.chars().take(12).collect::<String>());
            items.push(row::button(name, on(strip.is_some(), kit::AUDIO), cr(Rc::Throughs)));
        }
        items.push(row::stepper(gain, cr(Rc::Gain(-1)), cr(Rc::Gain(1))));
        if editor {
            items.push(row::button(c.way.label(), on(c.way != Way::Insert, kit::REC), cr(Rc::Way)));
            if c.way == Way::Insert {
                items.push(row::button("Wait for sound", on(c.wait, kit::REC), cr(Rc::Wait)));
            }
        } else {
            items.extend([
                row::button("Punch in", on(c.punch.0, kit::REC), cr(Rc::PunchIn)),
                row::button("Punch out", on(c.punch.1, kit::REC), cr(Rc::PunchOut)),
            ]);
        }
        items.extend([
            row::stepper(lead, cr(Rc::Lead(-1)), cr(Rc::Lead(1))),
            row::button("Loop takes", on(c.looped, kit::REC), cr(Rc::Loop)),
            row::stepper(nudge, cr(Rc::Nudge(-1)), cr(Rc::Nudge(1))),
            row::plain(format!("Catch last {BEFORE} s"), cr(Rc::Catch)),
            row::button("Render to edit", on(c.list == Some(List::Strips), kit::AUDIO), cr(Rc::Bounce)),
        ]);
        if !editor && self.has_takes() {
            items.push(row::button("Takes", on(c.lanes.open, kit::AUDIO), cr(Rc::Takes)));
        }
        if !c.all_that_plays() {
            let label = c.measured().map_or_else(|| "Measure delay".into(), |ms| format!("Delay {ms:.0} ms"));
            items.push(row::button(label, on(c.probing.is_some(), kit::AUDIO), cr(Rc::Measure)));
        }
        items
    }

    /// The take growing on the song as it is recorded, and the punch's edges, over the playlist's grid.
    fn rec_growing(&mut self, p: &mut Painter, g: Grid) {
        let Some(t) = self.rec.taking.as_ref().filter(|t| matches!(t.dest, Dest::Song(_))) else { return };
        let (Some(now), Some(tape)) = (t.beats.last(), &self.rec.tape) else { return };
        let here = t.clock.step(now.at as f64);
        let (from, to) = (t.kept.0, here.min(t.kept.1));
        let track = match t.dest {
            Dest::Song(_) => t.into.as_ref().map(|(_, stack)| stack.track),
            _ => None,
        };
        let span = (from as u32, to.ceil() as u32);
        let free =
            |k: &usize| self.project.clips.iter().all(|c| c.track != *k || c.at >= span.1 || c.at + c.len <= span.0);
        let track = track.unwrap_or_else(|| (0..).find(free).unwrap_or_default());
        let x = |step: f64| g.r.x + (step as f32 - g.x0) * g.px;
        let (x0, x1) = (x(from).max(g.r.x), x(to).min(g.r.x + g.r.w));
        let (y, row) = self.track_box(track);
        if x1 <= x0 || row <= 0.0 || y < g.r.y || y + row > g.r.y + g.r.h + 0.5 {
            return;
        }
        p.rect(x0, y + 2.0, x1 - x0, row - 5.0, 4.0, fade(kit::REC, 0x50));
        // What came last was played along with the song's place now; the rest lies back from there.
        let rate = f64::from(tape.rate);
        let back = |step: f64| now.came as f64 - (now.at as f64 - t.clock.frame(step)) / t.clock.map.rate() * rate;
        let n = ((x1 - x0) / 2.0).max(1.0) as usize;
        let left = f64::from((x0 - g.r.x) / g.px + g.x0);
        let first = back(left);
        let per = (back(f64::from((x1 - g.r.x) / g.px + g.x0)) - first) / n as f64;
        tape.columns(first, per, n, &mut self.rec.columns);
        let mid = y + row * 0.5;
        for (i, v) in self.rec.columns.iter().enumerate() {
            let h = (v.min(1.0) * (row - 12.0) * 0.5).max(0.5);
            p.rect(x0 + i as f32 * 2.0, mid - h, 1.5, h * 2.0, 0.0, kit::REC);
        }
    }
}

/// Names to pick from over the bottom of `r`, in as many columns as they need.
fn rows(p: &mut Painter, s: &mut State, r: Rect, names: &[&str], chosen: Option<usize>, t: impl Fn(usize) -> Cr) {
    let high = ((r.h / TOUCH) as usize).clamp(1, 8);
    let columns = names.len().div_ceil(high).max(1);
    let w = ((r.w - 2.0 * kit::S2) / columns as f32).min(if columns > 1 { 240.0 } else { 420.0 });
    let n = names.len().min(high);
    let b = Rect::new(r.x + kit::S2, r.y + r.h - n as f32 * TOUCH - kit::S1, w * columns as f32, n as f32 * TOUCH);
    p.layer();
    p.outlined(b.x, b.y, b.w, b.h, kit::R3, kit::INK2, 1.0, kit::LINE);
    for (i, name) in names.iter().enumerate() {
        let q = Rect::new(b.x + (i / high) as f32 * w, b.y + (i % high) as f32 * TOUCH, w, TOUCH);
        if chosen == Some(i) {
            p.rect(q.x + 2.0, q.y + 2.0, q.w - 4.0, q.h - 4.0, kit::R2, kit::INK4);
        }
        p.text_in(q.x + kit::S3, q.y + 29.0, q.w - 2.0 * kit::S3, kit::BODY, name);
        hit(s, q, Target::Create(t(i)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_recordings_in_one_second_are_named_apart() {
        assert_ne!(fresh(), fresh());
    }

    const RATE: u32 = 48_000;

    fn project() -> Project {
        Project { bpm: 120.0, clips: Vec::new(), ..Project::default() }
    }

    #[test]
    fn a_take_is_cut_to_the_punch_and_lies_in_time_with_the_song() {
        let p = project();
        // From step 16, a bar counted in: a step is 6000 frames, so the song starts at 96000.
        let clock = Clock::new(&p, 16, 16, 48_000.0);
        assert_eq!((clock.frame(16.0), clock.frame(32.0), clock.step(192_000.0)), (96_000.0, 192_000.0, 32.0));
        // The input ran 1000 frames before the song's start came to it, and clicks on step 32 as it was heard.
        let mut x = vec![[0.0; 2]; 400_000];
        x[1_000 + 192_000 - 500] = [0.9, 0.9];
        x[1_000 + 192_010 - 500] = [0.9, 0.9];
        let pass = Pass { from: 0, to: 300_000, input: 1_000.0 };
        let made = lay((&x, 500, RATE), &[pass], &clock, (24.0, 40.0), None).unwrap();
        assert_eq!((made.origin, made.span, made.takes.len()), (24, (24, 40), 1));
        let t = &made.takes[0];
        assert_eq!(t.len(), 96_000);
        assert_eq!((t.left[48_000], t.left[48_010]), (0.9, 0.9), "eight steps in, on the beat");
        // Over a clip whose file starts at step 8, the same sound lies sixteen steps further in.
        let made = lay((&x, 500, RATE), &[pass], &clock, (24.0, 40.0), Some(8)).unwrap();
        assert_eq!(made.takes[0].left[96_000 + 48_000], 0.9);
        assert!(lay((&x, 500, RATE), &[pass], &clock, (200.0, 240.0), None).is_none(), "never got there");
    }

    #[test]
    fn a_punch_into_a_clip_leaves_the_rest_of_it_and_stacks_the_takes() {
        let mut p = project();
        let mut c = Clip::new(2, 8, 32, Kind::Audio("/a.opus".into()));
        (c.offset, c.fades) = (4, (2, 3));
        p.clips.push(c);
        assert!(takes_into(&p, 0, 16).is_some() && takes_into(&p, 0, 40).is_none());
        let i = put(&mut p, Some(0), vec!["/b.opus".into(), "/c.opus".into()], 4, (16, 24));
        let mut spans: Vec<_> = p.clips.iter().map(|c| (c.at, c.len, c.offset, c.track, c.fades)).collect();
        spans.sort_unstable();
        assert_eq!(spans, [(8, 8, 4, 2, (2, 0)), (16, 8, 12, 2, (0, 0)), (24, 16, 20, 2, (0, 3))]);
        assert_eq!(p.clips[i].take_of(), Some((3, 3)), "the last plays, the first is what was there");
        assert_eq!(p.clips[i].kind, Kind::Audio("/c.opus".into()));
    }

    #[test]
    fn what_a_take_is_recorded_over_is_silent_there_and_nowhere_else() {
        let mut p = project();
        p.clips.push(Clip::new(0, 8, 32, Kind::Audio("/a.opus".into())));
        p.clips.push(Clip::new(1, 0, 64, Kind::Pattern(0)));
        let q = without(&p, 0, (16.0, 24.0)).unwrap();
        let mut spans: Vec<_> = q.clips.iter().map(|c| (c.track, c.at, c.len, c.mute)).collect();
        spans.sort_unstable();
        assert_eq!(spans, [(0, 8, 8, false), (0, 16, 8, true), (0, 24, 16, false), (1, 0, 64, false)]);
        let q = without(&p, 0, (4.0, f64::MAX));
        assert!(q.is_none(), "a take from before the clip becomes a clip of its own");
        let q = without(&p, 0, (8.0, f64::MAX)).unwrap();
        assert!(q.clips.len() == 2 && q.clips[0].mute, "all of it");
        p.clips[0].pitch = 2.0;
        assert!(without(&p, 0, (16.0, 24.0)).is_none(), "nor into one it would be heard in at another pitch");
        let mut r = Recorder::default();
        assert!(std::ptr::eq(r.heard(&p, None), &p), "nothing recorded, the song as it is");
    }

    #[test]
    fn a_new_take_goes_on_a_track_with_room() {
        let mut p = project();
        p.clips.push(Clip::new(0, 0, 16, Kind::Pattern(0)));
        let i = put(&mut p, None, vec!["/b.opus".into()], 4, (4, 12));
        assert_eq!((p.clips[i].track, p.clips[i].at, p.clips[i].len, p.clips[i].offset), (1, 4, 8, 0));
        let i = put(&mut p, None, vec!["/c.opus".into()], 16, (16, 20));
        assert_eq!(p.clips[i].track, 0, "after what is there");
        let mut whole = project();
        whole.clips.push(Clip::new(0, 4, 8, Kind::Audio("/a.opus".into())));
        let i = put(&mut whole, Some(0), vec!["/b.opus".into()], 4, (4, 20));
        assert_eq!((i, whole.clips.len(), whole.clips[0].len), (0, 1, 16), "a take over all of it runs on");
    }

    type Feed = Box<dyn FnMut(&[[f32; 2]])>;

    /// Create playing `p` with an input patched from its own output, `late` frames behind, on a tape.
    struct Rig {
        s: State,
        voice: Box<dyn djsugar_engine::Voice>,
        feed: Feed,
        behind: std::collections::VecDeque<[f32; 2]>,
        heard: Vec<f32>,
        lanes: usize,
    }

    fn rig(p: Project, late: usize) -> Rig {
        lanes(p, late, 1)
    }

    fn lanes(p: Project, late: usize, lanes: usize) -> Rig {
        let mut s = State::new(None, |_| None, None, RATE);
        s.view = crate::state::View::Create;
        let c = &mut s.create;
        (c.project, c.section, c.song) = (p, SONG, true);
        let (live, voice) = crate::create::live::Live::start(&c.project, c.what(), RATE as f32);
        let (desk, voice) = booth::open(voice, live.telemetry().clone(), RATE as f32);
        (c.live, c.booth) = (Some(live), Some(desk));
        let (line, feed) = Line::fed(RATE, lanes);
        c.rec.tape = Some(Tape::new(Input::Line(line), RATE).unwrap());
        c.rec.open = true;
        let behind = std::iter::repeat_n([0.0; 2], late * lanes).collect();
        Rig { lanes, s, voice, feed: Box::new(feed), behind, heard: Vec::new() }
    }

    impl Rig {
        /// Runs `n` buffers of 480 frames, the screen looking in now and then.
        fn run(&mut self, n: usize) {
            for k in 0..n {
                let (mut l, mut r) = ([0.0; 480], [0.0; 480]);
                self.voice.render(&mut l, &mut r);
                self.heard.extend(l);
                // Every lane but the second hears the song, each later one quieter.
                for (l, r) in l.iter().zip(&r) {
                    let g = |n: usize| if n == 1 { 0.0 } else { 1.0 / (n + 1) as f32 };
                    self.behind.extend((0..self.lanes).map(|n| [*l * g(n), *r * g(n)]));
                }
                let now: Vec<[f32; 2]> = self.behind.drain(..480 * self.lanes).collect();
                (self.feed)(&now);
                if k % 20 == 0 {
                    // Faster than sound plays, so the tape is let catch up: a busy machine would let its queue run over.
                    if let Some(t) = &self.s.create.rec.tape {
                        t.catch_up();
                    }
                    self.s.with_create(|c, s| c.refresh(s));
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
            self.settle();
        }

        /// Waits for a take that is being written.
        fn settle(&mut self) {
            // Until it is down: what is kept or written goes on off this thread (strips roll on with the music, so not those).
            while self.s.create.rec.keeping.is_some() || self.s.create.rec.writing.is_some() {
                self.s.with_create(|c, s| c.rec_tick(s));
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }

        fn press(&mut self, t: Rc) {
            self.s.create_press(Cr::Rec(t), (0.0, 0.0));
            self.settle();
        }
    }

    /// How far (in frames) `a` lies behind `b`, looked for within `most` either way.
    fn behind(a: &[f32], b: &[f32], most: i64) -> i64 {
        let alike = |d: i64| -> f64 {
            let at = |i: usize| usize::try_from(i as i64 + d).ok().and_then(|k| a.get(k)).copied().unwrap_or(0.0);
            b.iter().enumerate().map(|(i, v)| f64::from(at(i)) * f64::from(*v)).sum()
        };
        (-most..=most).max_by(|x, y| alike(*x).total_cmp(&alike(*y))).unwrap_or(0)
    }

    #[test]
    fn several_inputs_to_a_channel_are_a_channel_each() {
        let dir = std::env::temp_dir().join(format!("create-channels-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let mut p = project();
        p.clips.push(Clip::new(0, 0, 32, Kind::Pattern(0)));
        let mut r = lanes(p, 0, 3);
        r.s.create_press(Cr::Play, (0.0, 0.0));
        let was = r.s.create.project.channels.len();
        r.s.with_create(|c, s| c.rec_begin(s, Dest::Channel));
        r.run(150);
        r.press(Rc::Take);
        let made: Vec<_> =
            r.s.create.project.channels[was..].iter().map(|c| (c.name.clone(), c.sound.clone())).collect();
        assert_eq!(made.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["Take 1 in 1", "Take 1 in 2"]);
        assert_ne!(made[0].1, made[1].1, "each its own file");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_take_finds_its_clip_again_and_stays_out_of_another_project() {
        let dir = std::env::temp_dir().join(format!("create-astray-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        let sound = |k: usize| {
            let path = dir.join(format!("{k}.wav"));
            std::fs::write(&path, crate::sounds::wav(2, 48_000, &vec![0.5; 48_000 * 6])).unwrap();
            Kind::Audio(path)
        };
        let mut p = project();
        p.clips.extend([Clip::new(0, 0, 32, sound(0)), Clip::new(1, 0, 32, sound(1)), Clip::new(2, 0, 32, sound(2))]);
        let mut r = rig(p, 0);
        r.s.create.clip = Some(1);
        r.press(Rc::Take);
        r.run(60);
        r.s.create.project.clips.remove(0);
        r.run(60);
        r.press(Rc::Take);
        let clips = &r.s.create.project.clips;
        let takes: Vec<_> = clips.iter().filter(|c| c.takes.len() > 1).map(|c| c.track).collect();
        assert!(!takes.is_empty() && takes.iter().all(|t| *t == 1), "into the clip it was begun over: {takes:?}");
        r.press(Rc::Take);
        r.run(40);
        r.s.create.put_project(project(), None);
        r.run(20);
        assert!(!r.s.create.rec.recording() && r.s.create.project.clips.is_empty());
        assert!(r.s.create.rec.lost.as_ref().is_some_and(|p| p.exists()), "it waits to be found");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_take_begun_on_an_input_let_go_opens_it_anew_and_never_records_nothing() {
        let mut r = rig(project(), 0);
        let old = r.s.create.rec.tape.as_ref().map(|t| t.came.clone()).unwrap();
        r.s.create.rec.tape.as_ref().unwrap().let_go();
        r.press(Rc::Take);
        let c = &r.s.create;
        // The test has no devices to open again, so it is either a fresh input or none, and no take on the old one.
        let fresh = c.rec.tape.as_ref().is_some_and(|t| !std::sync::Arc::ptr_eq(&t.came, &old) && !t.is_away());
        assert!(fresh || (c.rec.tape.is_none() && !c.rec.recording()), "{:?}", c.rec.tape);
    }

    #[test]
    fn a_take_the_app_closed_on_is_found_and_opens_in_the_editor() {
        let dir = std::env::temp_dir().join(format!("create-lost-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let mut p = project();
        p.clips.push(Clip::new(0, 0, 32, Kind::Pattern(0)));
        let mut r = rig(p, 0);
        let unkept = || {
            let all = std::fs::read_dir(dir.join("create/takes")).into_iter().flatten().flatten();
            all.map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().starts_with("unfinished"))
        };
        r.press(Rc::Take);
        r.run(200);
        std::thread::sleep(std::time::Duration::from_millis(60));
        let copy = std::fs::read(unkept().expect("it is on disk as it comes")).unwrap();
        r.press(Rc::Take);
        assert!(unkept().is_none() && r.s.create.project.clips.len() == 2, "kept, it is there no more");
        // As if the app had gone in the middle of it.
        let path = dir.join("create/takes/unfinished-1-1.wav");
        std::fs::write(&path, copy).unwrap();
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(long_ago).unwrap();
        r.press(Rc::Open);
        r.press(Rc::Open);
        r.press(Rc::Lost);
        while r.s.create.editor.busy() {
            r.s.with_create(|c, s| c.ed_tick(s));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(r.s.create.editing() && r.s.create.rec.lost.is_none());
        let got = r.s.create.edit_sound();
        // A take in the editor stays on disk until the sound it is in is kept, or left for good. It is kept from the
        // first frame, not from the first sound: where the song is by now may be silent on a slow machine.
        // The input is patched in anew: opening the take may have taken longer than an unwatched input is held.
        r.s.create.rec.wait = false;
        let (line, feed) = Line::fed(RATE, r.lanes);
        r.s.create.rec.tape = Some(Tape::new(Input::Line(line), RATE).unwrap());
        r.feed = Box::new(feed);
        r.press(Rc::Take);
        r.run(60);
        // On disk as it comes, once the tape has had its turn.
        if let Some(t) = &r.s.create.rec.tape {
            t.catch_up();
        }
        // Written as the sound comes, off this thread: a slow runner may take a while to begin it.
        let from = std::time::Instant::now();
        while unkept().is_none() && from.elapsed().as_secs() < 10 {
            r.run(5);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(unkept().is_some(), "it is written as it comes");
        r.press(Rc::Take);
        assert!(unkept().is_some(), "kept while it is in the editor");
        let leave = |r: &mut Rig| r.s.create_press(Cr::Edit(super::super::edit::Ed::Done), (0.0, 0.0));
        leave(&mut r);
        assert!(unkept().is_some() && r.s.create.editing());
        leave(&mut r);
        assert!(unkept().is_none() && !r.s.create.editing());
        assert!(got.len() >= 90_000 && got.left.iter().any(|v| v.abs() > 0.1), "{} frames", got.len());
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_is_played_along_lands_on_the_song_where_it_was_played() {
        let dir = std::env::temp_dir().join(format!("create-rec-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let mut p = project();
        p.clips.push(Clip::new(0, 0, 32, Kind::Pattern(0)));
        p.looped = Some((16, 32));
        // The input comes 30 ms after the sound it is played to, and the recorder is told so.
        let mut r = rig(p, 1_440);
        r.s.create.rec.nudge = 30;
        r.press(Rc::PunchIn);
        r.press(Rc::PunchOut);
        r.press(Rc::Take);
        assert!(r.s.create.rec.recording());
        assert_eq!(r.s.create.rec.span().map(|s| s.0), Some(0), "led in by a bar");
        // From a bar before the punch, through it and a little on: 5 s at 500 ms a beat.
        r.run(500);
        assert!(!r.s.create.rec.recording(), "past the punch out it ends by itself");
        let c = r.s.create.project.clips.last().unwrap().clone();
        assert_eq!((c.at, c.len, c.offset), (16, 16, 0), "only the punch is kept");
        let Kind::Audio(path) = &c.kind else { panic!("{c:?}") };
        let t = sugar_decode::file(path).unwrap();
        assert_eq!(t.frames.len(), 96_000);
        let took: Vec<f32> = t.frames.iter().map(|f| f[0]).collect();
        let late = behind(&took[4_800..], &r.heard[96_000 + 4_800..][..60_000], 600);
        assert!(late.abs() <= 2, "off by {late} frames");

        // Round the loop twice and a bit: a take each time, stacked on that clip.
        r.press(Rc::Loop);
        r.press(Rc::Take);
        r.run(460);
        r.press(Rc::Take);
        r.run(1);
        let c = r.s.create.project.clips[r.s.create.clip.unwrap()].clone();
        assert_eq!((c.at, c.len, c.take_of()), (16, 16, Some((4, 4))), "the one before, two whole and the last");

        // Their lanes are open under the song, in line with it: a drag along one plays that part of it.
        for (w, h) in [(890.0, 411.0), (412.0, 915.0), (1600.0, 1000.0)] {
            super::super::tests::paint_at(&mut r.s, w, h);
            let lane =
                r.s.rect_of(Target::Create(Cr::Rec(Rc::Lane(lanes::Ln::Sweep(0))))).expect("the first take's lane");
            let song = r.s.rect_of(Target::Create(Cr::Lane)).expect("the song");
            assert!(lane.h >= TOUCH && lane.y >= song.y + song.h && lane.y + lane.h <= h, "{lane:?} under {song:?}");
        }
        // Every take down on disk before one is chosen from: the last is still written off this thread.
        let from = std::time::Instant::now();
        while (r.s.create.rec.keeping.is_some() || r.s.create.rec.writing.is_some()) && from.elapsed().as_secs() < 30 {
            r.s.with_create(|c, s| c.rec_tick(s));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let c = r.s.create.project.clips[r.s.create.clip.unwrap()].clone();
        assert_eq!(c.take_of(), Some((4, 4)), "all four are down");
        let g = r.s.create.lanes;
        let x = |step: f32| g.r.x + (step - g.x0) * g.px;
        r.s.create_press(Cr::Rec(Rc::Lane(lanes::Ln::Sweep(1))), (x(20.2), 0.0));
        r.s.create_drag(Cr::Rec(Rc::Lane(lanes::Ln::Sweep(1))), x(23.8), 0.0);
        r.s.create_release(Cr::Rec(Rc::Lane(lanes::Ln::Sweep(1))), (x(23.8), 0.0));
        let c = &r.s.create.project.clips[r.s.create.clip.unwrap()];
        let all = |r: &Rig| {
            r.s.create
                .project
                .clips
                .iter()
                .map(|c| format!("{} {} {:?} {:?}", c.at, c.len, c.kind, c.takes))
                .collect::<Vec<_>>()
        };
        assert_eq!((c.at, c.len, c.take_of()), (20, 4, Some((2, 4))), "out to whole steps, of {:#?}", all(&r));
        r.press(Rc::Lane(lanes::Ln::All(0)));
        let c = &r.s.create.project.clips[r.s.create.clip.unwrap()];
        assert_eq!((c.at, c.len, c.take_of()), (16, 16, Some((1, 4))));
        let _ = std::fs::remove_dir_all(dir);
        crate::store::keep_in(None);
    }

    #[test]
    fn each_input_with_something_in_it_gets_a_track_of_its_own() {
        let dir = std::env::temp_dir().join(format!("create-lanes-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let mut p = project();
        p.clips.push(Clip::new(0, 0, 32, Kind::Pattern(0)));
        let mut r = lanes(p, 0, 3);
        r.press(Rc::Take);
        r.run(150);
        r.press(Rc::Take);
        r.run(1);
        let made: Vec<_> = r.s.create.project.clips[1..].iter().map(|c| (c.track, c.at, c.kind.clone())).collect();
        assert_eq!(made.len(), 2, "the silent one is left out: {made:?}");
        assert_eq!((made[0].0, made[0].1, made[1].0, made[1].1), (1, 0, 2, 0));
        let top = |k: &Kind| {
            let Kind::Audio(path) = k else { panic!() };
            sugar_decode::file(path).unwrap().frames.iter().fold(0.0f32, |m, f| m.max(f[0].abs()))
        };
        let (a, b) = (top(&made[0].2), top(&made[1].2));
        assert!((a / b - 3.0).abs() < 0.3, "the first and the third: {a} and {b}");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_take_heard_through_a_strip_lands_on_it() {
        let dir = std::env::temp_dir().join(format!("create-through-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let mut p = project();
        p.clips.push(Clip::new(0, 0, 32, Kind::Pattern(0)));
        p.strips[2].inserts[0] = Insert::new(4);
        let mut r = rig(p, 0);
        r.press(Rc::Through(3));
        r.run(1);
        assert!(r.s.create.rec.hear == Hearing::On && r.s.create.rec.runs.is_some());
        r.press(Rc::Take);
        r.run(100);
        r.press(Rc::Take);
        let p = &r.s.create.project;
        let c = &p.clips[r.s.create.clip.unwrap()];
        assert_eq!((p.track(c.track).strip, p.track(0).strip), (2, 0));
        r.press(Rc::Through(0));
        r.run(1);
        assert!(r.s.create.rec.runs.is_none());
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    impl Rig {
        /// Plays `n` lots of 20 buffers, the strips' keeper looking in at its own pace, and waits for what was kept.
        fn play_armed(&mut self, n: usize) {
            self.s.create.recording = true;
            self.s.create_press(Cr::Play, (0.0, 0.0));
            assert!(self.s.create.rec.strips_roll(), "Record and Play are enough");
            for _ in 0..n {
                self.run(20);
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            self.s.create_press(Cr::Play, (0.0, 0.0));
            self.run(41);
            while self.s.create.rec.writing.is_some() {
                self.s.with_create(|c, s| c.rec_tick(s));
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
    }

    #[test]
    fn an_armed_strip_lands_on_the_song_to_the_frame_with_no_input_at_all() {
        let dir = std::env::temp_dir().join(format!("create-arm-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let mut p = project();
        p.clips.push(Clip::new(0, 0, 32, Kind::Pattern(0)));
        // A limiter holds the drums back; the take is as if it did not.
        let limiter = djsugar_studio::fx::EffectKind::ALL
            .iter()
            .position(|k| *k == djsugar_studio::fx::EffectKind::Limiter)
            .map_or(0, |n| n as u8 + 1);
        p.strips[1].inserts[0] = Insert::new(limiter);
        p.strips[1].output = 3;
        let want = render::bounce(&p, 1, (0, 16), RATE);
        let mut r = rig(p, 0);
        (r.s.create.rec.tape, r.s.create.rec.open) = (None, false);
        r.s.with_create(|c, s| c.mix_press(s, super::super::mixer::Mx::Arm(1)));
        assert_eq!(r.s.create.armed_for(Arm::Out), [1]);
        r.play_armed(12);
        let c = r.s.create.project.clips.last().unwrap().clone();
        assert_eq!((c.at, c.offset, c.name.as_str()), (0, 0, "Drums take"));
        assert_eq!(r.s.create.project.track(c.track).strip, 3, "it plays where its strip does");
        let Kind::Audio(path) = &c.kind else { panic!("{c:?}") };
        let took: Vec<f32> = sugar_decode::file(path).unwrap().frames.iter().map(|f| f[0]).collect();
        let late = behind(&took[..90_000], &want.left[4_800..][..60_000], 6_000);
        assert_eq!(late, 4_800, "on its own frames");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_end_of_a_take_is_told_whole_whatever_came_of_it() {
        let lost = |n: usize| Some((n, "No space".to_owned()));
        let ended = |laid: usize, lost, note: Option<&str>, input| Ended {
            strips: Some(strips::Came { laid, lost, note: note.map(str::to_owned) }),
            input,
            edit: None,
        };
        let silent = || Some(Came::Nothing("Nothing was heard"));
        for (e, want) in [
            (ended(0, None, None, None), "The armed strips played nothing"),
            (ended(0, None, None, silent()), "Nothing was heard"),
            (ended(0, None, None, Some(Came::Kept(1, 1))), "The take is on the song"),
            (ended(0, None, None, Some(Came::Kept(3, 1))), "3 takes: sweep across one to use it there"),
            (ended(0, None, None, Some(Came::Kept(1, 2))), "2 inputs are on the song, each on its own track"),
            (
                ended(1, None, None, None),
                "The strip is on the song as sound: mute what played it to hear the take alone",
            ),
            (ended(2, None, None, None), "2 strips are on the song as sound: mute what played them to hear the takes"),
            (ended(2, None, None, Some(Came::Kept(1, 1))), "On the song: 2 strips' takes and the input's"),
            (ended(1, None, None, silent()), "Nothing was heard. On the song: a strip's take"),
            (ended(1, None, Some("Only some"), None), "Only some. On the song: a strip's take"),
            (ended(0, lost(3), None, None), "No space: 3 strips' takes are lost"),
            (
                ended(1, lost(1), None, Some(Came::Lost("No space".into()))),
                "No space: a strip's take is lost. Lost take opens what came in. On the song: a strip's take",
            ),
        ] {
            assert_eq!(told(&e), want);
        }
    }

    #[test]
    fn a_take_that_cannot_be_written_says_why_and_not_where() {
        let path = std::env::temp_dir().join(format!("create-nowhere-{}", std::process::id())).join("take.opus");
        let why = write_take(&path, &Sample::mono(48_000.0, vec![0.1; 4_800])).unwrap_err();
        assert!(!why.contains("take") && !why.contains("error") && why.len() < 40, "{why}");
    }

    #[test]
    fn an_armed_input_is_heard_through_its_strip_and_play_records_it_there() {
        let dir = std::env::temp_dir().join(format!("create-in-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let mut p = project();
        p.clips.push(Clip::new(0, 0, 16, Kind::Pattern(0)));
        let mut r = rig(p, 0);
        let c = &mut r.s.create;
        // The strip is turned upside down and down by half: what comes in is heard so.
        (c.project.strips[2].flip, c.project.strips[2].volume, c.project.strips[0].volume) = (true, 0.5, 1.0);
        r.s.with_create(|c, s| [1, 2].map(|i| c.arm(s, i, Some(Arm::In))));
        assert_eq!(r.s.create.armed_for(Arm::In), [2], "one input, one strip");
        assert_eq!((r.s.create.goes_through(), r.s.create.rec.hear), (Some(2), Hearing::On));
        // The patched line stays: another would be a real one.
        r.s.create.rec.within = Some(r.s.create.project.strips[2].id);
        let (mut tx, rx) = rtrb::RingBuffer::new(96_000);
        let c = &r.s.create;
        c.live.as_ref().unwrap().play_in(Some((2, c.booth.as_ref().unwrap().within(Hear::new(rx, 1.0)))));
        // As much comes as is played, a little ahead of it.
        for _ in 0..40 {
            (0..480).for_each(|_| tx.push([0.4; 2]).unwrap());
            r.run(1);
        }
        let end = r.heard[r.heard.len() - 1];
        assert!((end + 0.2).abs() < 1e-3, "through the strip: {end}");
        // Its own sound armed too, the take is one step to undo.
        r.s.with_create(|c, s| c.arm(s, 1, Some(Arm::Out)));
        r.s.create.recording = true;
        r.s.create_press(Cr::Play, (0.0, 0.0));
        assert!(r.s.create.rec.recording(), "Record and Play are enough");
        for _ in 0..8 {
            r.run(20);
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        r.s.create_press(Cr::Play, (0.0, 0.0));
        r.run(41);
        while r.s.create.rec.busy() && (r.s.create.rec.writing.is_some() || r.s.create.rec.keeping.is_some()) {
            r.s.with_create(|c, s| c.rec_tick(s));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let p = &r.s.create.project;
        assert_eq!(p.clips.len(), 3, "the beat, the strip and the input");
        let on: Vec<usize> = p.clips[1..].iter().map(|c| p.track(c.track).strip).collect();
        assert!(on.contains(&2) && on.contains(&0), "the input plays into its strip, the drums where they did: {on:?}");
        assert!(p.clips[1..].iter().all(|c| c.track != 0), "not among clips that play elsewhere");
        let toast = r.s.toast.as_ref().unwrap().0.clone();
        assert_eq!(toast, "On the song: a strip's take and the input's");
        r.s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(r.s.create.project.clips.len(), 1);
        // Another strip picked in the recorder takes the arm's place.
        r.s.create.rec.tape = None;
        r.press(Rc::Through(4));
        assert_eq!((r.s.create.armed_for(Arm::In).len(), r.s.create.goes_through()), (0, Some(3)));
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_inputs_take_plays_into_its_strip_and_leaves_other_clips_where_they_play() {
        let mut p = project();
        // The first track is free after the beat, the second here but not in another arrangement.
        p.clips.push(Clip::new(0, 0, 16, Kind::Pattern(0)));
        p.arrangements.push(crate::create::Arrangement {
            clips: vec![Clip::new(1, 0, 16, Kind::Pattern(0))],
            ..Default::default()
        });
        let mut r = rig(p, 0);
        r.s.create.rec.tape = None;
        r.s.with_create(|c, s| c.arm(s, 2, Some(Arm::In)));
        let slot = away("create-test-take", || Ok(vec![(vec![PathBuf::from("take.opus")], 16, (16, 24))]));
        r.s.create.rec.keeping = Some(Keeping { into: None, channel: None, safe: None, slot });
        while r.s.create.rec.keeping.is_some() {
            r.s.with_create(|c, s| c.rec_tick(s));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let p = &r.s.create.project;
        let take = p.clips.last().unwrap();
        assert_eq!((take.at, take.track, p.track(take.track).strip), (16, 2, 2));
        assert_eq!((p.track(0).strip, p.track(1).strip), (0, 0), "the beats play where they did, here and there");
    }

    #[test]
    fn a_strips_take_ends_at_a_pause_and_waits_with_the_music_for_the_first_key() {
        let dir = std::env::temp_dir().join(format!("create-arm-pause-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let mut p = project();
        p.clips.push(Clip::new(0, 0, 32, Kind::Pattern(0)));
        let mut r = rig(p, 0);
        (r.s.create.rec.tape, r.s.create.rec.open, r.s.create.recording) = (None, false, true);
        r.s.with_create(|c, s| c.mix_press(s, super::super::mixer::Mx::Arm(1)));
        r.s.create_press(Cr::Play, (0.0, 0.0));
        r.run(20);
        let pause = Cr::Transport(super::super::transport::Tp::Pause);
        r.s.create_press(pause, (0.0, 0.0));
        assert!(!r.s.create.held(), "the take would have a hole in it");
        r.run(20);
        assert!(!r.s.create.rec.strips_roll());
        r.s.create_press(Cr::Transport(super::super::transport::Tp::Wait), (0.0, 0.0));
        r.s.create_press(Cr::Play, (0.0, 0.0));
        assert!(r.s.create.waiting() && r.s.create.rec.strips_roll());
        r.s.create_press(Cr::Play, (0.0, 0.0));
        assert!(!r.s.create.waiting() && !r.s.create.rec.strips_roll(), "called off, nothing is kept");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_strips_take_leaves_other_arrangements_alone_and_the_master_is_not_armed() {
        let dir = std::env::temp_dir().join(format!("create-arm2-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let mut p = project();
        // Vocals on the second track of the first arrangement; the second one is open, with only the beat.
        p.clips.push(Clip::new(1, 0, 16, Kind::Audio("/vocals.opus".into())));
        p.track_mut(1).strip = 2;
        p.add_arrangement();
        p.clips = vec![Clip::new(0, 0, 32, Kind::Pattern(0))];
        // The drums are heard through a send alone.
        p.strips[1].output = crate::create::NOWHERE;
        p.strips[1].sends = vec![crate::create::SendTo { to: 3, level: 0.5, pre: false }];
        let mut r = rig(p, 0);
        r.s.with_create(|c, s| [0, 1].map(|i| c.mix_press(s, super::super::mixer::Mx::Arm(i))));
        assert_eq!(r.s.create.armed_for(Arm::Out), [1], "the master is for Export");
        r.play_armed(6);
        let c = r.s.create.project.clips.last().unwrap().clone();
        assert!(c.track > 1 && c.mute, "on a track no arrangement plays, waiting: {c:?}");
        assert_eq!(r.s.create.project.track(1).strip, 2, "the vocals still go through their strip");
        // Without Record nothing is kept.
        r.s.create.recording = false;
        r.s.create_press(Cr::Play, (0.0, 0.0));
        assert!(!r.s.create.rec.strips_roll());
        r.s.create_press(Cr::Play, (0.0, 0.0));
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn another_take_goes_over_all_of_a_comp_and_the_old_one_is_silent_meanwhile() {
        let dir = std::env::temp_dir().join(format!("create-again-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        let mut p = project();
        // A comp of two takes from bar 2 to 3, loud all through; nothing else plays.
        let files = [0, 1].map(|k| {
            let path = dir.join(format!("{k}.wav"));
            std::fs::write(&path, crate::sounds::wav(2, 48_000, &vec![0.5; 48_000 * 6])).unwrap();
            path
        });
        let clip = Clip { takes: files.to_vec(), ..Clip::new(0, 16, 16, Kind::Audio(files[0].clone())) };
        p.clips.push(clip);
        p.comp_take(0, 1, (24 * STEP, 32 * STEP));
        let mut r = rig(p, 0);
        r.s.create.clip = Some(1);
        r.press(Rc::Takes);
        assert!(r.s.create.rec.lanes.open);
        r.press(Rc::Take);
        assert_eq!(r.s.create.rec.span().map(|s| s.0), Some(0), "led in by a bar, though no punch was set");
        r.run(480);
        assert!(!r.s.create.rec.recording(), "and it ends with the comp");
        assert!(r.heard[96_000 + 2_000..192_000 - 2_000].iter().all(|x| x.abs() < 1e-3), "silent while sung over");
        let c = &r.s.create;
        assert_eq!(c.project.clips.len(), 1, "one piece again");
        let clip = &c.project.clips[0];
        assert_eq!((clip.at, clip.len, clip.take_of()), (16, 16, Some((3, 3))));
        // Two whole rounds more, over the same part, though the song has no loop of its own.
        r.press(Rc::Loop);
        r.press(Rc::Take);
        r.run(460);
        r.press(Rc::Take);
        assert_eq!(r.s.create.project.clips[0].takes.len(), 6, "two whole and the last");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_take_in_the_editor_goes_in_where_it_was_played_along() {
        let dir = std::env::temp_dir().join(format!("create-over-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        let mut r = rig(project(), 960);
        r.s.create.rec.nudge = 20;
        // Two seconds with a click at each half, opened as a take; what is heard is what comes in.
        let mut x = vec![0.0; 96_000];
        (0..4).for_each(|k| x[k * 24_000 + 6_000..][..40].fill(0.6));
        r.s.with_create(|c, s| c.ed_take(s, Sample::mono(48_000.0, x.clone())));
        r.press(Rc::Way);
        r.press(Rc::Way);
        r.press(Rc::Lead(-8));
        assert!(!r.s.create.rec.over());
        r.s.create.edit_pick(24_000..72_000);
        r.press(Rc::Take);
        assert!(r.s.create.rec.over(), "over what is picked");
        r.s.create_press(Cr::Edit(super::super::edit::Ed::Delete), (0.0, 0.0));
        r.run(200);
        assert!(!r.s.create.rec.recording(), "it ends by itself past the part");
        let got = r.s.create.edit_sound().left;
        assert_eq!(got.len(), 96_000);
        // On top of itself, in time: the clicks inside are twice as loud, those outside as they were.
        for (k, loud) in [(0, 0.6), (1, 1.2), (2, 1.2), (3, 0.6)] {
            let v = got[k * 24_000 + 6_020];
            assert!((v - loud).abs() < 0.01, "click {k}: {v}");
        }
        assert!(got.iter().filter(|v| **v != 0.0).count() <= 4 * 40 + 8, "to within two frames");

        // Round and round: three times through are three takes.
        r.press(Rc::Loop);
        r.press(Rc::Take);
        r.run(340);
        r.press(Rc::Take);
        let steps = r.s.create.edit_steps();
        assert_eq!(steps[steps.len() - 3..], ["Take 1", "Take 2", "Take 3"], "{steps:?}");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_delay_is_measured_and_what_came_before_is_caught() {
        let dir = std::env::temp_dir().join(format!("create-delay-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        let mut r = rig(project(), 2_000);
        r.s.create.rec.inputs = vec!["Mic".into(), ALL_THAT_PLAYS.into()];
        r.press(Rc::Measure);
        r.run(100);
        std::thread::sleep(PROBED);
        r.run(1);
        let ms = r.s.create.rec.measured().expect("the probe is heard");
        assert!((ms - 2_000.0 / 48.0).abs() < 0.1, "{ms} ms for 41.67");
        let mut again = Recorder { inputs: vec!["Mic".into()], ..Recorder::default() };
        again.load();
        assert!((again.measured().unwrap() - ms).abs() < 0.01, "kept for the next time");
        r.press(Rc::Catch);
        assert!(!r.s.create.editing(), "nothing but silence came since");
        r.s.create_press(Cr::Play, (0.0, 0.0));
        r.s.create.project.clips.push(Clip::new(0, 0, 32, Kind::Pattern(0)));
        r.run(100);
        std::thread::sleep(std::time::Duration::from_millis(40));
        r.press(Rc::Catch);
        assert!(r.s.create.editing(), "what was played opens in the editor");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_recorder_stands_under_the_song_with_room_to_touch() {
        for (w, h) in [(772.0, 360.0), (890.0, 411.0), (412.0, 915.0), (1600.0, 1000.0)] {
            let mut r = rig(project(), 0);
            r.s.create.rec.inputs = vec!["Mic".into(), ALL_THAT_PLAYS.into()];
            super::super::tests::paint_at(&mut r.s, w, h);
            let lanes = r.s.rect_of(Target::Create(Cr::Lane)).expect("the song still shows");
            assert!(lanes.h >= 60.0, "{lanes:?} at {w}");
            for t in [Rc::Take, Rc::Inputs, Rc::Hear, Rc::PunchIn, Rc::Loop, Rc::Gain(1), Rc::Nudge(-1)] {
                let b = r.s.rect_of(Target::Create(Cr::Rec(t))).unwrap_or_else(|| panic!("{t:?} at {w}"));
                assert!(b.w >= TOUCH && b.h >= TOUCH && b.x + b.w <= w + 0.5 && b.y + b.h <= h + 0.5, "{t:?}: {b:?}");
                assert!(b.y >= lanes.y + lanes.h - 1.0, "{t:?} covers the song");
            }
            r.press(Rc::Inputs);
            r.s.create.rec.inputs = vec!["Mic".into(), ALL_THAT_PLAYS.into()];
            super::super::tests::paint_at(&mut r.s, w, h);
            assert!(r.s.rect_of(Target::Create(Cr::Rec(Rc::Input(1)))).is_some());
        }
    }

    #[test]
    fn the_recorder_stands_under_the_editors_sound_too() {
        for (w, h) in [(772.0, 360.0), (890.0, 411.0), (412.0, 915.0), (1600.0, 1000.0)] {
            let mut r = rig(project(), 0);
            r.s.create.rec.inputs = vec!["Mic".into(), ALL_THAT_PLAYS.into()];
            r.s.with_create(|c, s| c.ed_take(s, Sample::mono(48_000.0, vec![0.3; 96_000])));
            super::super::tests::paint_at(&mut r.s, w, h);
            let ed = |t| Target::Create(Cr::Edit(t));
            let wave = r.s.rect_of(ed(super::super::edit::Ed::Wave)).expect("the sound still shows");
            assert!(wave.h >= 60.0, "{wave:?} at {w}");
            for t in [Rc::Take, Rc::Inputs, Rc::Hear, Rc::Way, Rc::Loop, Rc::Lead(1), Rc::Nudge(-1)] {
                let b = r.s.rect_of(Target::Create(Cr::Rec(t))).unwrap_or_else(|| panic!("{t:?} at {w}"));
                assert!(b.w >= TOUCH && b.h >= TOUCH && b.x + b.w <= w + 0.5 && b.y + b.h <= h + 0.5, "{t:?}: {b:?}");
                assert!(b.y >= wave.y + wave.h - 1.0, "{t:?} covers the sound");
            }
            assert!(r.s.rect_of(Target::Create(Cr::Rec(Rc::PunchIn))).is_none(), "the part picked is the punch");
        }
    }

    /// The recorder open under the song, and a take growing on it, as pictures.
    #[test]
    #[ignore = "writes pictures"]
    fn recorder_shots() {
        let Ok(out) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&out).unwrap();
        crate::store::keep_in(Some(PathBuf::from(&out).join("kept")));
        for (tag, w, h, scale) in [("phone", 2316, 1080, 2.6), ("tall", 1080, 2316, 2.6), ("desktop", 1920, 1080, 1.0)]
        {
            let mut p = project();
            p.clips.push(Clip::new(0, 0, 64, Kind::Pattern(0)));
            p.looped = Some((8, 32));
            let mut r = rig(p, 1_440);
            r.s.create.rec.inputs = vec!["Built-in microphone".into(), ALL_THAT_PLAYS.into()];
            r.press(Rc::PunchIn);
            r.press(Rc::Take);
            r.run(300);
            super::super::tests::shot(&mut r.s, (w, h, scale), &format!("{out}/{tag}-record.ppm"));
            r.press(Rc::Take);
            let x = (0..192_000).map(|i| (i as f32 * 0.02).sin() * (-((i % 24_000) as f32) / 6_000.0).exp() * 0.8);
            r.s.with_create(|c, s| c.ed_take(s, Sample::mono(48_000.0, x.collect())));
            r.press(Rc::Way);
            r.press(Rc::Way);
            super::super::tests::shot(&mut r.s, (w, h, scale), &format!("{out}/{tag}-over.ppm"));
            r.s.create.edit_pick(48_000..144_000);
            r.press(Rc::Take);
            r.run(210);
            super::super::tests::shot(&mut r.s, (w, h, scale), &format!("{out}/{tag}-over.ppm"));
        }
    }
}
