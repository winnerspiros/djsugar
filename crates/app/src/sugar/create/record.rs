//! Recording sound into Create: from a microphone or an interface's channels, or all that plays, heard back while
//! it is played; onto the song in time with it, punched in and out or a take each time round the loop; or into the
//! audio editor or a new channel.

use std::path::PathBuf;

use djsugar_engine::capture::{Line, Pick};
use djsugar_studio::{Sample, TempoMap};
use sugar_layout::Rect;
use sugar_ui::Painter;

use super::edit::row;
use super::kit::{self, Look, TOUCH};
use super::{Cr, Create, Grid, SONG, hit, playlist_wave, say};
use crate::create::render::{self, TICK};
use crate::create::sound::Edit;
use crate::create::{Clip, Insert, Kind, Project, STEP, Sound};
use crate::state::{State, Target};
use crate::sugar::fade;

pub mod booth;
mod comp;
mod tape;

use booth::{Beat, Chain, Hear};
use tape::{BEFORE, Input, Pass, Tape, delay, passes};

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
    Hear,
    /// The list of strips to hear the input through, and one picked: 0 for none.
    Throughs,
    Through(u16),
    Gain(i8),
    PunchIn,
    PunchOut,
    /// Goes round the loop region, a take each time.
    Loop,
    /// Milliseconds a take is moved earlier.
    Nudge(i8),
    /// Plays a sound and listens for it, to know how late the input comes.
    Measure,
    /// What came in before Record was pressed, into the editor.
    Catch,
    /// The chosen clip's takes in lanes under the song, opened and shut.
    Takes,
    /// A take's lane, by its place: a drag plays that part from it, a tap on its name all of it.
    Lane(u8),
    Whole(u8),
    /// The next takes, when they do not all fit.
    LanePage,
    /// Takes that no piece plays are forgotten.
    KeepPlayed,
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
}

/// Steps the song may run on past its end while recording: half an hour at 120.
const ON: u32 = 14_400;
/// The level's strip over the recorder's buttons.
const METER: f32 = 6.0;
/// The most inputs recorded at once, each to a track of its own.
const LANES: usize = 8;
/// The least height the song keeps over the takes.
const SONG_LEAST: f32 = 150.0;
/// From this height the takes and the recorder both have room.
const ROOMY: f32 = 520.0;
/// How long a probe is listened for.
const PROBED: std::time::Duration = std::time::Duration::from_millis(1_300);
/// An input that never gets over this has nothing in it: 60 dB under full.
const SILENT: f32 = 1e-3;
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
    ways: Vec<Vec<Pick>>,
    way: usize,
    /// Decibels.
    gain: f32,
    hear: bool,
    /// The strip it is heard through and its takes go to, and what of it is running.
    through: Option<usize>,
    runs: Option<Runs>,
    punch: (bool, bool),
    looped: bool,
    /// Milliseconds.
    nudge: i32,
    tape: Option<Tape>,
    /// The main mix's feed while nothing records it.
    mix: Option<djsugar_engine::MasterFeed>,
    taking: Option<Taking>,
    /// The probe being listened for, and since when.
    probing: Option<(Vec<f32>, std::time::Instant)>,
    /// Milliseconds each input was measured to come late, by its name.
    late: Vec<(String, f64)>,
    /// The takes are open, the page of them shown, and the part being dragged over a lane: its take and ticks.
    takes: bool,
    page: usize,
    brush: Option<(u8, u32, u32)>,
    level: f32,
    columns: Vec<f32>,
}

impl Default for Recorder {
    fn default() -> Self {
        Recorder {
            open: false,
            list: None,
            inputs: Vec::new(),
            input: 0,
            ways: Vec::new(),
            way: 0,
            gain: 0.0,
            hear: false,
            through: None,
            runs: None,
            punch: (false, false),
            looped: false,
            nudge: 0,
            tape: None,
            mix: None,
            taking: None,
            probing: None,
            late: Vec::new(),
            takes: false,
            page: 0,
            brush: None,
            level: 0.0,
            columns: Vec::new(),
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
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    pub fn seconds(&self) -> f32 {
        self.tape.as_ref().filter(|_| self.recording()).map_or(0.0, Tape::seconds)
    }

    /// The inputs there are now, the one used last still picked.
    pub fn look(&mut self) {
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
        let late = text.lines().filter_map(|l| l.strip_prefix("late=")?.split_once(' '));
        self.late = late.filter_map(|(ms, name)| Some((name.to_owned(), ms.parse().ok()?))).collect();
        of("input").map(str::to_owned)
    }

    fn save(&self) {
        let name = self.inputs.get(self.input).map_or("", String::as_str);
        let mut text = format!("input={name}\ngain={:.0}\nnudge={}\n", self.gain, self.nudge);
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

    fn close(&mut self) {
        self.probing = None;
        if let Some(t) = self.tape.take() {
            self.mix = t.close().or(self.mix.take());
        }
    }
}

/// How the takes of one recording lie on the song: the step their files start at, the steps kept, and each pass's
/// sound from that step on, at `rate`.
#[derive(Debug, PartialEq)]
struct Laid {
    origin: u32,
    span: (u32, u32),
    takes: Vec<Sample>,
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
    let rate = f64::from(rate);
    let out = clock.map.rate();
    let (lo, hi) = (clock.frame(kept.0), if kept.1.is_finite() { clock.frame(kept.1) } else { f64::MAX });
    let cut: Vec<(f64, f64, &Pass)> = all
        .iter()
        .map(|p| ((p.from as f64).max(lo), (p.to as f64).min(hi), p))
        .filter(|(a, b, _)| b > a && clock.step(*b) - clock.step(*a) >= LEAST)
        .collect();
    let from = cut.iter().map(|c| clock.step(c.0)).fold(f64::MAX, f64::min);
    let to = cut.iter().map(|c| clock.step(c.1)).fold(0.0, f64::max);
    if cut.is_empty() {
        return None;
    }
    let span = ((from + 0.01).floor() as u32, (to - 0.01).ceil() as u32);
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

/// The takes `files` (which start at `origin`) put on the song over `span`: into clip `on` where it lies, which is
/// cut there so the rest of it plays on as it did, or as a clip of their own on a track with room. The last take
/// plays, the others wait behind it. Gives the clip.
fn put(p: &mut Project, on: Option<usize>, files: Vec<PathBuf>, origin: u32, (from, to): (u32, u32)) -> usize {
    let (Some(last), over) = (files.last().cloned(), on.and_then(|i| p.clips.get(i).cloned())) else {
        return on.unwrap_or_default();
    };
    let Some((i, c, was)) = over.and_then(|c| match &c.kind {
        Kind::Audio(was) => Some((on?, c.clone(), was.clone())),
        _ => None,
    }) else {
        let free = |t: &usize| p.clips.iter().all(|c| c.track != *t || c.at >= to || c.at + c.len <= from);
        let track = (0..).find(free).unwrap_or_default();
        let mut c = Clip::new(track, from, to - from, Kind::Audio(last));
        c.offset = from - origin;
        c.takes = files;
        p.clips.push(c);
        return p.clips.len() - 1;
    };
    let end = c.at + c.len;
    let mut mid = c.cut_front(from - c.at);
    // A take may run on past the clip's end; one inside it leaves the rest.
    mid.len = to - from;
    if mid.takes.is_empty() {
        mid.takes.push(was);
    }
    mid.takes.extend(files);
    mid.kind = Kind::Audio(last);
    if to < end {
        mid.fades.1 = 0;
        p.clips.push(c.cut_front(to - c.at));
    }
    if from > c.at {
        p.clips[i].len = from - c.at;
        p.clips[i].fades = (c.fades.0.min(from - c.at), 0);
        p.clips.push(mid);
        return p.clips.len() - 1;
    }
    mid.fades.0 = c.fades.0.min(mid.len);
    p.clips[i] = mid;
    i
}

/// Whether takes can go into this clip: an audio one, played as it is, that `span` starts in.
fn takes_into(c: &Clip, span: (u32, u32)) -> bool {
    matches!(c.kind, Kind::Audio(_))
        && !c.reverse
        && !c.fit
        && c.speed == 1.0
        && c.fine == (0, 0, 0)
        && c.offset <= c.at
        && c.at <= span.0
        && span.0 < c.at + c.len
}

impl Create {
    /// Opens the input picked, to see its level and hear it; false when it cannot be.
    fn line_up(&mut self, s: &mut State) -> bool {
        if self.rec.tape.is_some() {
            return true;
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
            Line::open(&r.inputs[r.input], r.ways.get(r.way).map_or(&[][..], |w| w))
                .map(|(l, heard)| (Input::Line(l), Some(heard)))
        };
        let made = opened.and_then(|(input, heard)| Ok((Tape::new(input, s.out_rate)?, heard)));
        match made {
            Ok((tape, heard)) => {
                r.ways = Pick::all(tape.channels).into_iter().map(|p| vec![p]).collect();
                if tape.channels > 1 {
                    r.ways.push((0..tape.channels.min(LANES)).map(Pick::One).collect());
                }
                tape.gain(djsugar_studio::dsp::db_to_gain(r.gain));
                let step = f64::from(tape.rate) / f64::from(s.out_rate.max(1));
                r.tape = Some(tape);
                self.start(s);
                if let Some(desk) = &mut self.booth {
                    desk.hear(heard.map(|rx| Hear::new(rx, step)));
                }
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

    /// Keeps what the input is heard through as the strip now is.
    fn strip_heard(&mut self) {
        let of = |i: usize| self.project.strips.get(i).filter(|_| self.rec.hear);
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
            let g = if self.rec.hear { djsugar_studio::dsp::db_to_gain(self.rec.gain) } else { 0.0 };
            desk.loudness(g);
        }
    }

    /// Lets the input go when nothing shows or uses it.
    fn line_down(&mut self) {
        if let Some(desk) = &mut self.booth {
            desk.hear(None);
            desk.note(None);
        }
        self.rec.close();
    }

    pub(super) fn rec_press(&mut self, s: &mut State, t: Rc) {
        // While a take runs, only what does not change it.
        if self.rec.probing.is_some() && t != Rc::Open {
            return say(s, "Still listening for the sound it played".into());
        }
        // While a take runs, only what does not change it.
        if self.rec.recording() && !matches!(t, Rc::Take | Rc::Hear | Rc::Nudge(_) | Rc::Gain(_)) {
            return say(s, "Stop the take first".into());
        }
        if t == Rc::Take {
            return if self.rec.recording() { self.rec_end(s) } else { self.rec_begin(s, Dest::Song(self.clip)) };
        }
        let r = &mut self.rec;
        match t {
            Rc::Take => {}
            Rc::Takes => {
                r.takes ^= true;
                (r.page, r.brush) = (0, None);
                let many = self.clip.is_some_and(|i| comp::stack(&self.project, i).is_some());
                if r.takes && !many {
                    r.takes = false;
                    say(s, "Choose a clip with more than one take: Loop takes records them".into());
                }
            }
            Rc::LanePage => r.page += 1,
            Rc::Lane(n) => {
                let at = self.lane_tick(self.tap.0, false);
                self.rec.brush = Some((n, at, at));
            }
            Rc::Whole(n) => self.choose_take(n, (0, u32::MAX)),
            Rc::KeepPlayed => {
                let Some(i) = self.clip else { return };
                self.edit();
                let n = comp::keep_played(&mut self.project, i);
                say(s, format!("{n} takes left out of the clip; their files are kept"));
            }
            Rc::Measure => self.measure(s),
            Rc::Catch => {
                let Some(t) = &r.tape else {
                    return say(s, "Open the recorder first: it listens while it is open".into());
                };
                let (x, rate) = (t.before(), t.rate as f32);
                if x.len() < rate as usize / 10 || x.iter().all(|f| f[0].abs().max(f[1].abs()) < 1e-4) {
                    return say(s, "Nothing has come in yet".into());
                }
                let (left, right) = x.into_iter().map(|f| (f[0], f[1])).unzip();
                self.rec_kept(s, Dest::Editor, Sample { rate, left, right });
            }
            Rc::Open => {
                r.open ^= true;
                r.list = None;
                if r.open {
                    r.look();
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
                (r.ways, r.way) = (Vec::new(), 0);
                r.save();
                self.line_down();
                self.line_up(s);
            }
            Rc::Channels => {
                r.way = (r.way + 1) % r.ways.len().max(1);
                self.line_down();
                self.line_up(s);
            }
            Rc::Hear => {
                r.hear ^= true;
                self.hear_back();
            }
            Rc::Throughs => r.list = (r.list != Some(List::Through)).then_some(List::Through),
            Rc::Through(i) => {
                r.list = None;
                r.through = usize::from(i).checked_sub(1);
                // Picked to be heard through, it is heard.
                r.hear |= r.through.is_some();
                self.hear_back();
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
                if self.project.looped.is_none() && (r.looped || r.punch != (false, false)) {
                    say(s, "Drag along the ruler for the part to record".into());
                }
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

    /// The song's tick at `x`, on the step before it, or after it with `up`; finer steps when zoomed in.
    fn lane_tick(&self, x: f32, up: bool) -> u32 {
        let step = if self.lanes.px >= 28.0 { STEP / 4 } else { STEP };
        let t = (self.lanes.step_at(x).max(0.0) * STEP as f32) as u32;
        if up { t.div_ceil(step) * step } else { t / step * step }
    }

    /// Plays take `n` of the chosen clip's over some of its ticks.
    fn choose_take(&mut self, n: u8, part: (u32, u32)) {
        let Some(i) = self.clip else { return };
        let take = comp::stack(&self.project, i).and_then(|s| s.takes.get(usize::from(n)).cloned());
        if let Some(take) = take {
            self.edit();
            self.list.sel.clear();
            self.clip = comp::choose(&mut self.project, i, &take, part).or(self.clip);
        }
    }

    pub(super) fn rec_drag(&mut self, t: Rc, x: f32) {
        let (from, to) = (self.tap.0.min(x), self.tap.0.max(x));
        let part = (self.lane_tick(from, false), self.lane_tick(to, true));
        if let (Rc::Lane(n), Some(b)) = (t, &mut self.rec.brush) {
            *b = (n, part.0, part.1);
        }
    }

    pub(super) fn rec_release(&mut self) {
        if let Some((n, a, b)) = self.rec.brush.take().filter(|b| b.2 > b.1) {
            self.choose_take(n, (a, b));
        }
    }

    /// Plays a quarter second of noise out of the speakers and listens for it.
    fn measure(&mut self, s: &mut State) {
        if !self.line_up(s) || !self.start(s) {
            return;
        }
        let (Some(desk), Some(tape)) = (&mut self.booth, &self.rec.tape) else { return };
        let probe = djsugar_engine::round_trip::probe(desk.rate as u32);
        tape.keep();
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
        if !self.line_up(s) || !self.start(s) {
            return;
        }
        let song = matches!(dest, Dest::Song(_));
        let p = &self.project;
        let bar = p.bar_steps().max(1);
        let r = &self.rec;
        let region = p.looped.filter(|(a, b)| b > a);
        let (from, kept, round) = match region.filter(|_| song) {
            Some((a, b)) if r.looped => (a, (f64::from(a), f64::from(b)), (a, b)),
            Some((a, b)) if r.punch != (false, false) => {
                let from = if self.cursor < a { self.cursor } else { p.bar_start(a.saturating_sub(bar)) };
                let from = if r.punch.0 { from } else { self.cursor.min(b.saturating_sub(1)) };
                let kept =
                    (f64::from(if r.punch.0 { a } else { from }), if r.punch.1 { f64::from(b) } else { f64::MAX });
                (from, kept, (from, from + ON))
            }
            _ => (self.cursor, (f64::from(self.cursor), f64::MAX), (self.cursor, self.cursor + ON)),
        };
        if song && region.is_none() && (r.looped || r.punch != (false, false)) {
            return say(s, "Drag along the ruler for the part to record".into());
        }
        let lead = if song && self.count_in { bar } else { 0 };
        let rate = self.booth.as_ref().map_or(48_000.0, |b| b.rate);
        let clock = Clock::new(p, from, lead, rate);
        self.rec.taking = Some(Taking { dest, clock, kept, round, beats: Vec::new(), ran: false });
        if let Some(t) = &self.rec.tape {
            t.keep();
        }
        if !song {
            return;
        }
        (self.song, self.launch) = (true, false);
        let (what, plan) = (self.what(), self.plan(true));
        if let Some(live) = &mut self.live {
            live.plan(plan);
            live.sync(super::mixer_auto::played(&mut self.desk.auto, &self.project), what);
            live.play();
        }
        // After the song's own start, so no note is of where it was before.
        if let (Some(desk), Some(t)) = (&mut self.booth, &self.rec.tape) {
            desk.note(Some(t.came.clone()));
        }
    }

    /// Ends the take and puts it where it goes.
    pub(super) fn rec_end(&mut self, s: &mut State) {
        let Some(mut t) = self.rec.taking.take() else { return };
        let song = matches!(t.dest, Dest::Song(_));
        if song && self.live.as_ref().is_some_and(|l| l.playing()) {
            self.play(s);
        }
        let late = self.lateness(s);
        let Some(tape) = &self.rec.tape else { return };
        let ((x, first), rate, latest) = (tape.cut(), tape.rate, tape.looked);
        if let Some(desk) = &mut self.booth {
            desk.beats(&mut t.beats);
            desk.note(None);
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
            return say(s, "Nothing was heard".into());
        }
        let Dest::Song(on) = t.dest else {
            // The editor holds one sound: all of them together.
            if t.dest == Dest::Editor && lanes.len() > 1 {
                let n = lanes.iter().map(Vec::len).min().unwrap_or(0);
                let sum = |i: usize| lanes.iter().fold([0.0f32; 2], |a, x| [a[0] + x[i][0], a[1] + x[i][1]]);
                lanes = vec![(0..n).map(sum).collect()];
            }
            for x in lanes {
                let (left, right) = x.into_iter().map(|f| (f[0], f[1])).unzip();
                self.rec_kept(s, t.dest, Sample { rate: rate as f32, left, right });
            }
            return;
        };
        let out = self.booth.as_ref().map_or(48_000.0, |b| f64::from(b.rate));
        let round = (t.clock.frame(f64::from(t.round.0)) as u64, t.clock.frame(f64::from(t.round.1)).round() as u64);
        let all = passes(&t.beats, (out, f64::from(rate)), late, round, latest);
        let Some(dir) = super::sound::own_dir("takes") else { return say(s, "No room to keep the take".into()) };
        let stamp = super::sound::stamp();
        let mut ready = Vec::new();
        for (lane, x) in lanes.iter().enumerate() {
            let laid = |origin| lay((x, first, rate), &all, &t.clock, t.kept, origin);
            let Some(mut made) = laid(None) else { return say(s, "Stopped before the part to record".into()) };
            // The first input goes into the clip chosen, the others on tracks of their own.
            let into = |i: &usize| self.project.clips.get(*i).is_some_and(|c| takes_into(c, made.span));
            let on = on.filter(|_| lane == 0).filter(into);
            if let Some(c) = on.and_then(|i| self.project.clips.get(i)) {
                // In a clip's stack every take starts where the first does, so a cut piece can play any of them.
                made = laid(Some(c.at - c.offset)).unwrap_or(made);
            }
            let mut files = Vec::new();
            for (k, take) in made.takes.iter().enumerate() {
                let path = dir.join(format!("take-{stamp}-{}-{}.opus", lane + 1, k + 1));
                if let Err(e) = super::sound::write_audio(&path, take) {
                    return say(s, e);
                }
                files.push(path);
            }
            ready.push((on, files, made.origin, made.span));
        }
        self.edit();
        let (n, tracks) = (ready.iter().map(|r| r.1.len()).max().unwrap_or(0), ready.len());
        let mut chosen = None;
        for (on, files, origin, span) in ready {
            let i = put(&mut self.project, on, files, origin, span);
            // A take on a track of its own plays through what it was heard through.
            if let Some(strip) = self.rec.through.filter(|k| on.is_none() && *k < self.project.strips.len()) {
                let track = self.project.clips[i].track;
                if self.project.clips.iter().filter(|c| c.track == track).count() == 1 {
                    self.project.track_mut(track).strip = strip;
                }
            }
            chosen = chosen.or(Some(i));
        }
        self.clip = chosen;
        self.section = SONG;
        // Several at once are there to be chosen from.
        (self.rec.takes, self.rec.page) = (self.rec.takes || n > 1, 0);
        let told = match (n, tracks) {
            (2.., _) => format!("{n} takes are on the song: drag along one to play that part of it"),
            (_, 2..) => format!("{tracks} inputs are on the song, each on its own track"),
            _ => "The take is on the song".into(),
        };
        say(s, told);
    }

    /// A take that was not onto the song, given to the editor or to a channel of its own.
    fn rec_kept(&mut self, s: &mut State, dest: Dest, x: Sample) {
        if dest == Dest::Editor {
            return self.ed_take(s, x);
        }
        let Some(dir) = super::sound::own_dir("takes") else { return say(s, "No room to keep the take".into()) };
        let n = self.project.channels.iter().filter(|c| c.name.starts_with("Take")).count() + 1;
        let path = dir.join(format!("take-{}-{n}.opus", super::sound::stamp()));
        if let Err(e) = super::sound::write_audio(&path, &x) {
            return say(s, e);
        }
        self.edit();
        self.channel = self.project.add_channel(&format!("Take {n}"), Sound::Sample(path, Edit::default()));
        say(s, format!("Take {n} is a channel"));
    }

    /// Follows the input and the song while something records; the song stopped, or played past the punch out,
    /// ends the take.
    pub(super) fn rec_tick(&mut self, s: &mut State) {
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
        if !matches!(t.dest, Dest::Song(_)) {
            return;
        }
        if let Some(desk) = &mut self.booth {
            desk.beats(&mut t.beats);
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
        let stack = self.clip.filter(|_| self.rec.takes).and_then(|i| comp::stack(&self.project, i));
        // On a low screen the takes and the recorder take turns: closing the takes brings the buttons back.
        let bar = self.rec.open && (stack.is_none() || r.h >= ROOMY || self.rec.recording());
        let items = if bar { self.rec_items() } else { Vec::new() };
        let (places, high) = row::places(p, r.w, &items);
        let h = if bar { high + 2.0 * kit::S1 + METER } else { 0.0 };
        // The song keeps three of its rows at least.
        let most = (((r.h - h - SONG_LEAST) / TOUCH) as usize).max(1);
        let lanes = stack.as_ref().map_or(0, |s| s.takes.len().min(most));
        let under = if lanes > 0 { TOUCH + lanes as f32 * TOUCH } else { 0.0 };
        self.playlist(p, s, Rect::new(r.x, r.y, r.w, r.h - h - under));
        self.rec_growing(p, self.lanes);
        let room = Rect::new(r.x, r.y, r.w, r.h - h);
        if let Some(stack) = stack {
            self.take_lanes(p, s, Rect::new(r.x, r.y + room.h - under, r.w, under), &stack, lanes);
        }
        if !bar {
            return;
        }
        // Over the song's last row, which may reach under it.
        p.layer();
        let (x, y) = (r.x, room.y + room.h);
        p.rect(x, y, r.w, h, 0.0, kit::INK2);
        p.rect(x, y, r.w, 1.0, 0.0, kit::LINE);
        hit(s, Rect::new(x, y, r.w, h), Target::Create(Cr::Shield));
        // The level along the top edge, on the ear's scale: 60 dB of it.
        let level = (1.0 + 20.0 * self.rec.level.max(1e-4).log10() / 60.0).clamp(0.0, 1.0);
        let tint = if self.rec.level >= 0.99 { kit::REC } else { kit::PLAY };
        p.rect(x + kit::S2, y + 2.0, r.w - 2.0 * kit::S2, 3.0, 1.5, kit::INK0);
        p.rect(x + kit::S2, y + 2.0, (r.w - 2.0 * kit::S2) * level, 3.0, 1.5, tint);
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
                let now = self.rec.through.map_or(0, |i| i + 1);
                rows(p, s, room, &names, Some(now), |i| Cr::Rec(Rc::Through(i as u16)));
            }
            None => {}
        }
    }

    /// The takes of `stack`, `rows` of them to a page, each in a lane in line with the song over it: the parts that
    /// play lit, the rest dim, and what is dragged over ringed.
    fn take_lanes(&mut self, p: &mut Painter, s: &mut State, r: Rect, stack: &comp::Stack, rows: usize) {
        let g = self.lanes;
        p.layer();
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK1);
        p.rect(r.x, r.y, r.w, 1.0, 0.0, kit::LINE);
        hit(s, r, Target::Create(Cr::Shield));
        let pages = stack.takes.len().div_ceil(rows.max(1)).max(1);
        let page = self.rec.page % pages;
        let cr = Cr::Rec;
        let mut items =
            vec![row::plain("Close", cr(Rc::Takes)), row::plain("Keep only what plays", cr(Rc::KeepPlayed))];
        if pages > 1 {
            items.push(row::plain(format!("Page {}/{pages}", page + 1), cr(Rc::LanePage)));
        }
        let (places, _) = row::places(p, r.w, &items);
        row::draw(p, s, (r.x, r.y), &places, &items);
        let end = places.last().map_or(0.0, |b| b.x + b.w) + kit::S3;
        if r.w - end > 120.0 {
            let hint = format!("{} takes: drag along one to play that part of it", stack.takes.len());
            p.text_in(r.x + end, r.y + 29.0, r.w - end - kit::S2, kit::SMALL, &hint);
        }
        let x = |ticks: u32| g.r.x + (ticks as f32 / STEP as f32 - g.x0) * g.px;
        let shown = |a: u32, b: u32| (x(a).clamp(g.r.x, g.r.x + g.r.w), x(b).clamp(g.r.x, g.r.x + g.r.w));
        let own = self.project.clips[stack.pieces[0]].clone();
        for (row, (n, take)) in stack.takes.iter().enumerate().skip(page * rows).take(rows).enumerate() {
            let y = r.y + TOUCH + row as f32 * TOUCH;
            let lane = Rect::new(g.r.x, y + 2.0, g.r.w, TOUCH - 4.0);
            let name = Rect::new(r.x, y, g.r.x - r.x - 1.0, TOUCH);
            let whole = stack.pieces.iter().all(|&k| self.project.clips[k].kind == Kind::Audio(take.clone()));
            p.rect(name.x, name.y, name.w, name.h - 1.0, 0.0, if whole { kit::INK3 } else { kit::INK2 });
            p.text_in(name.x + kit::S3, y + 29.0, name.w - kit::S4, kit::BODY, &format!("Take {}", n + 1));
            hit(s, name, Target::Create(cr(Rc::Whole(n as u8))));
            let (a, b) = shown(stack.span.0, stack.span.1);
            if b > a {
                p.rect(a, lane.y, b - a, lane.h, kit::R1, kit::INK0);
            }
            hit(s, Rect::new(g.r.x, y, g.r.w, TOUCH), Target::Create(cr(Rc::Lane(n as u8))));
            let (peaks, bpm) = self.list.waves.get(take, false);
            let mut parts = vec![(stack.span, false)];
            parts.extend(stack.pieces.iter().filter_map(|&k| {
                let c = &self.project.clips[k];
                (c.kind == Kind::Audio(take.clone())).then(|| ((c.at_ticks(), c.end_ticks()), true))
            }));
            for ((from, to), plays) in parts {
                let (a, b) = shown(from, to);
                if b - a < 1.0 {
                    continue;
                }
                if plays {
                    let fill = crate::create::look::mix(kit::INK2, kit::AUDIO, 0.27);
                    p.outlined(a, lane.y, b - a, lane.h, kit::R1, fill, 1.0, fade(kit::AUDIO, 0x8c));
                }
                let Some(w) = &peaks else { continue };
                // The take as if one clip played all of it, seen through this part.
                let mut c = own.clone();
                let start = (i64::from(own.at_ticks()) - i64::from(own.offset_ticks())).max(0) as u32;
                c.set_ticks(start, stack.span.1.saturating_sub(start).max(1), 0);
                c.fades = (0, 0);
                let per = playlist_wave::frames_per_step(&self.project, &c, w, bpm);
                let body = Rect::new(a, lane.y + 3.0, b - a, lane.h - 6.0);
                let ink = if plays { kit::AUDIO } else { fade(kit::TEXT3, 0x90) };
                playlist_wave::draw(p, body, (x(start), g.px), &c, w, per, ink);
            }
            if let Some((_, from, to)) = self.rec.brush.filter(|b| usize::from(b.0) == n && b.2 > b.1) {
                let (a, b) = shown(from.max(stack.span.0), to.min(stack.span.1).max(stack.span.0));
                p.outlined(a, lane.y, b - a, lane.h, kit::R1, fade(kit::SUGAR, 0x18), 1.5, kit::TEXT);
            }
        }
        p.rect(g.r.x - 1.0, r.y + TOUCH, 1.0, r.h - TOUCH, 0.0, kit::LINE);
    }

    /// The recorder's buttons as they stand.
    fn rec_items(&self) -> Vec<row::Item<'static>> {
        let c = &self.rec;
        let on = |b: bool, tint: u32| if b { Look::On(tint) } else { Look::Quiet };
        let rec = c.recording();
        let label = if rec { format!("Stop {:.1}s", c.seconds()) } else { "Record".into() };
        let name = c.inputs.get(c.input).map_or("Input", String::as_str);
        let name: String = name.chars().take(22).collect();
        let pick = match c.ways.get(c.way).map(Vec::as_slice) {
            Some([Pick::Two(i)]) => format!("In {}+{}", i + 1, i + 2),
            Some([Pick::One(i)]) => format!("In {}", i + 1),
            Some(all) => format!("In 1 to {}, each", all.len()),
            None => "In".into(),
        };
        let gain = format!("Gain {:+.0}", c.gain);
        let nudge = format!("Earlier {} ms", c.nudge);
        let cr = Cr::Rec;
        let mut items = vec![
            row::button(label, if rec { Look::Main(kit::REC) } else { Look::On(kit::REC) }, cr(Rc::Take)),
            row::button(name, on(c.list == Some(List::Inputs), kit::AUDIO), cr(Rc::Inputs)),
        ];
        if c.ways.len() > 1 && !c.all_that_plays() {
            items.push(row::plain(pick, cr(Rc::Channels)));
        }
        if !c.all_that_plays() {
            items.push(row::button("Hear", on(c.hear, kit::AUDIO), cr(Rc::Hear)));
            let strip = c.through.and_then(|i| self.project.strips.get(i));
            let name = strip.map_or_else(|| "Through".into(), |s| s.name.chars().take(12).collect::<String>());
            items.push(row::button(name, on(strip.is_some(), kit::AUDIO), cr(Rc::Throughs)));
        }
        items.extend([
            row::stepper(gain, cr(Rc::Gain(-1)), cr(Rc::Gain(1))),
            row::button("Punch in", on(c.punch.0, kit::REC), cr(Rc::PunchIn)),
            row::button("Punch out", on(c.punch.1, kit::REC), cr(Rc::PunchOut)),
            row::button("Loop takes", on(c.looped, kit::REC), cr(Rc::Loop)),
            row::stepper(nudge, cr(Rc::Nudge(-1)), cr(Rc::Nudge(1))),
            row::plain(format!("Catch last {BEFORE} s"), cr(Rc::Catch)),
            row::button("Render to edit", on(c.list == Some(List::Strips), kit::AUDIO), cr(Rc::Bounce)),
        ]);
        if self.clip.is_some_and(|i| comp::stack(&self.project, i).is_some()) {
            items.push(row::button("Takes", on(c.takes, kit::AUDIO), cr(Rc::Takes)));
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
            Dest::Song(Some(i)) => self.project.clips.get(i).map(|c| c.track),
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
        assert!(takes_into(&p.clips[0], (16, 24)));
        let i = put(&mut p, Some(0), vec!["/b.opus".into(), "/c.opus".into()], 4, (16, 24));
        let mut spans: Vec<_> = p.clips.iter().map(|c| (c.at, c.len, c.offset, c.track, c.fades)).collect();
        spans.sort_unstable();
        assert_eq!(spans, [(8, 8, 4, 2, (2, 0)), (16, 8, 12, 2, (0, 0)), (24, 16, 20, 2, (0, 3))]);
        assert_eq!(p.clips[i].take_of(), Some((3, 3)), "the last plays, the first is what was there");
        assert_eq!(p.clips[i].kind, Kind::Audio("/c.opus".into()));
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
                    self.s.with_create(|c, s| c.refresh(s));
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
        }

        fn press(&mut self, t: Rc) {
            self.s.create_press(Cr::Rec(t), (0.0, 0.0));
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
            let lane = r.s.rect_of(Target::Create(Cr::Rec(Rc::Lane(0)))).expect("the first take's lane");
            let song = r.s.rect_of(Target::Create(Cr::Lane)).expect("the song");
            assert!(lane.h >= TOUCH && lane.y >= song.y + song.h && lane.y + lane.h <= h, "{lane:?} under {song:?}");
        }
        let g = r.s.create.lanes;
        let x = |step: f32| g.r.x + (step - g.x0) * g.px;
        r.s.create_press(Cr::Rec(Rc::Lane(1)), (x(20.2), 0.0));
        r.s.create_drag(Cr::Rec(Rc::Lane(1)), x(23.8), 0.0);
        r.s.create_release(Cr::Rec(Rc::Lane(1)), (x(23.8), 0.0));
        let c = &r.s.create.project.clips[r.s.create.clip.unwrap()];
        assert_eq!((c.at, c.len, c.take_of()), (20, 4, Some((2, 4))), "out to whole steps");
        r.press(Rc::Whole(0));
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
        assert!(r.s.create.rec.hear && r.s.create.rec.runs.is_some());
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
            r.press(Rc::PunchIn);
            r.press(Rc::Loop);
            r.press(Rc::Take);
            r.run(800);
            r.press(Rc::Take);
            r.press(Rc::Lane(0));
            let g = r.s.create.lanes;
            r.s.create_drag(Cr::Rec(Rc::Lane(0)), g.r.x + 200.0, 0.0);
            super::super::tests::shot(&mut r.s, (w, h, scale), &format!("{out}/{tag}-takes.ppm"));
            std::thread::sleep(std::time::Duration::from_millis(1_500));
            super::super::tests::shot(&mut r.s, (w, h, scale), &format!("{out}/{tag}-takes.ppm"));
        }
    }
}
