//! The MIXER section: strips with live meters on a decibel scale, the chosen strip's column beside them (its
//! effects, where it goes, its own switches and tools), the routing of every channel and strip as one grid, and
//! the master's loudness: LUFS, true peak, correlation and spectrum of the song, EQ moves and auto-master.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use djsugar_studio::fx::{EffectKind, EffectSpec};
use djsugar_studio::loudness::{self, BANDS, CEILING, Mastering, Report};
use djsugar_studio::mixer::Level;
use djsugar_studio::param::{ParamId, STRIP_PAN, STRIP_SEND, STRIP_TRIM, STRIP_WIDTH, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::fxui::{Dial, Fx, db_text, dial, pan_text};
use super::fxui_pics::correlation_ink;
use super::kit::{self, S1, S2, S3, S4};
use super::mixer_auto::{Am, Auto};
use super::mixer_follow::Fo;
use super::mixer_many::{Many, dim};
use super::mixer_slots::{Act, Hand, light_of};
use super::playlist::Home;
use super::{Cr, Create, DIM, Grab, Named, SMALL, SUGAR, TEXT, TOUCH, chip, fade, hit, say};
use crate::create::live::Live;
use crate::create::render::{self, What};
use crate::create::{COLOURS, Clip, Ear, Group, Insert, Kind, NOWHERE, Project, SLOTS, SendTo, Strip, look};
use crate::state::{Key, Mods, State, Target};

mod arm;
pub(super) mod groups;
pub(super) mod keys;
mod map;
pub mod mixes;
mod time;

pub(super) const STRIP_W: f32 = 120.0;
/// A strip's head: its colour, name and which slots are filled.
const HEAD: f32 = 48.0;
/// The column beside the strips, shown when there is room for it and still a few strips.
const SIDE_W: f32 = 320.0;
const SIDE_MIN: f32 = 700.0;
/// From this height on, strips list their effects over the fader and show the chosen strip's cables under it.
const TALL: f32 = 560.0;
const CABLES: f32 = 44.0;
/// From this height on, the column keeps the loudness under its tabs.
const TWO: f32 = 800.0;
/// The routing grid's cells and the names left of them.
const CELL: f32 = 56.0;
const NAMES: f32 = 128.0;

/// One colour per role: levels in the safe, hot and over ranges, sends, mute and solo.
pub(super) const SAFE: u32 = kit::LEVELS[0];
pub(super) const HOT: u32 = kit::LEVELS[1];
pub(super) const OVER: u32 = kit::LEVELS[2];
pub(super) const SENDS: u32 = kit::AUDIO;
const MUTED: u32 = kit::REC;
const SOLOED: u32 = kit::AUTO;

const TITLE: Style = Style { colour: DIM, ..kit::LABEL };
pub(super) const NAME: Style = Style::new(12.5, Weight::Semibold, TEXT);
pub(super) const VALUE: Style = Style::new(11.0, Weight::Semibold, TEXT);
pub(super) const TINY: Style = Style::new(9.0, Weight::Semibold, kit::TEXT3);
const BIG: Style = Style::new(26.0, Weight::Semibold, TEXT);

/// Loudness targets the master is brought to, in LUFS; the first is where streaming plays.
pub const TARGETS: [f32; 4] = [loudness::STREAMING, -11.0, -9.0, -16.0];
/// Render, correct, render again: the limiter squeezes some of each boost away.
const PASSES: u8 = 2;
/// Fader decibels from the bottom stop to the top.
const FLOOR_DB: f32 = -60.0;
/// Decibels a second the meters fall by, and the peak line once it has been held.
const FALL: f32 = 60.0;
const HELD_FALL: f32 = 24.0;
/// How long peak lines are held, in seconds, by name.
const HOLDS: [(&str, f32); 4] = [("Hold 1 s", 1.0), ("Hold 3 s", 3.0), ("Hold peaks", f32::INFINITY), ("No hold", 0.0)];

/// What is worked out off the screen's thread, and what came of it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Task {
    Measure,
    Master,
    Reference,
    Bounce,
}

#[derive(Debug)]
enum Done {
    Measured(Report),
    /// The master's new chain and fader, and the song through them.
    Mastered(Vec<Insert>, f32, Report),
    Reference(String, Report),
    /// What the strip of this id put out, as a file with the gain it needs, how many steps it is of and of which
    /// arrangement.
    Bounced(u16, (PathBuf, f32), (u32, Home)),
    Failed(String),
}

type Measured = Arc<Mutex<Option<Done>>>;

/// What a press in the mixer touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mx {
    /// A strip's head: chosen, or with LINK on, moved together with the others linked.
    Pick(usize),
    /// The strip beside the chosen one: the chosen one sends there, or no longer does.
    Feed(usize),
    /// The section's own tools.
    Add,
    /// Up to 125 inserts at once, those nothing uses taken away, and the map of them all.
    All,
    Tidy,
    Overview,
    Routes,
    Link,
    Compare,
    /// The column shut, where it covers the strips.
    Shut,
    Tab(u8),
    /// A slot's effect opened (or carried up and down to another place), and its light.
    Slot(u8),
    SlotOn(u8),
    /// The first empty slot, to pick an effect for.
    Fill,
    /// The same on any strip: a slot's row, its light, and the place after the last.
    Row(usize, u8),
    Lamp(usize, u8),
    Plus(usize),
    /// Something done with the slot whose menu is open, and the menu shut.
    Act(Act),
    ActShut,
    /// A send tapped before or after the fader, and taken away.
    Pre(u8),
    Unsend(u8),
    /// A list of strips to pick from, one picked, and the list shut.
    Ask(Ask),
    To(usize),
    Keys(keys::Ky),
    /// The mixes kept by name.
    Mixes(mixes::Mi),
    /// A strip armed for recording, or no longer.
    Arm(usize),
    Group(groups::Gp),
    /// Every way through the mixer waits for the latest.
    InStep,
    /// The next time peak lines are held for.
    Hold,
    Flip,
    Swap,
    FxOff,
    Colour(u8),
    Do(Tool),
    /// A crossing of the routing grid: the row's channel or strip and the column's strip.
    Cross(usize, usize),
    /// The routing as a map or a grid, and a place on the map: a channel, then the strips.
    Map,
    Node(usize),
    /// A pane's ground, which a finger scrolls.
    Ground(u8),
    /// The master's tools: measure, auto-master, the target, an equalizer that evens it out, a reference; and the
    /// next way of drawing the sound.
    Loud(u8),
    /// The strip's time and its knobs that follow a sound.
    Follow(Fo),
    /// The auto mix and its sheet.
    Auto(Am),
}

/// What a strip is picked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    Output,
    Send,
    /// To make way for this one.
    Duck,
    /// Where the effect in this slot goes.
    Effect(u8),
    /// None: the mixes kept by name are listed there.
    Mixes,
}

/// What can be done to the whole strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
    Clone,
    Remove,
    Left,
    Right,
    Copy,
    Paste,
    /// What the strip puts out as an audio clip on the song.
    Bounce,
}

/// Panes that scroll: the strips, the routing grid, the column, the auto mix's list.
const PANES: usize = 4;
pub(super) const STRIPS: u8 = 0;
const GRID_PANE: u8 = 1;
const SIDE: u8 = 2;
pub(super) const AUTO_PANE: u8 = 3;

/// A strip's level by side: its peaks and their held line, its RMS, as gains; and whether it went over since last
/// tapped.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Meter {
    pub peak: [f32; 2],
    pub held: [f32; 2],
    pub rms: [f32; 2],
    pub over: bool,
    /// Seconds each held line still stands, and the loudest there was since playing began or the head was tapped.
    pub rest: [f32; 2],
    pub most: f32,
}

impl Meter {
    /// How high the held peak stands on a meter, 0 to 1.
    pub fn shown(&self) -> f32 {
        let held = self.held[0].max(self.held[1]);
        if held <= 1e-3 { 0.0 } else { meter_at(20.0 * held.log10()) }
    }

    /// The louder side now.
    pub fn level(&self) -> f32 {
        self.peak[0].max(self.peak[1])
    }

    /// Takes the level `got`, `dt` seconds after the last, its peak lines held for `hold`.
    fn take(&mut self, got: Level, dt: f32, hold: f32) {
        let fall = |by: f32| 10f32.powf(-by * dt / 20.0);
        self.rms = got.rms;
        for (side, &x) in got.peak.iter().enumerate() {
            self.peak[side] = x.max(self.peak[side] * fall(FALL));
            if x >= self.held[side] {
                (self.held[side], self.rest[side]) = (x, hold);
            } else if self.rest[side] > 0.0 {
                self.rest[side] -= dt;
            } else {
                self.held[side] = (self.held[side] * fall(HELD_FALL)).max(self.peak[side]);
            }
            self.over |= x >= 1.0;
            self.most = self.most.max(x);
        }
    }

    /// Forgets its peaks, as from the start.
    fn clear(&mut self) {
        *self = Meter { rms: self.rms, ..Meter::default() };
    }
}

/// The mixer's own state, one field of [`Create`].
#[derive(Debug, Default)]
pub struct Desk {
    pub(super) meters: Vec<Meter>,
    levels: Vec<Level>,
    /// When the meters were last moved, whether the song played then, and the hold picked of [`HOLDS`].
    moved: Option<std::time::Instant>,
    played: bool,
    hold: usize,
    /// The strip chosen, whose column stands beside the strips, or over them once `open` where they are narrow.
    pub(super) strip: usize,
    pub(super) open: bool,
    pub(super) tab: u8,
    pub(super) routes: bool,
    /// The routing drawn as a map, the strips on it, and the wire in hand: the place it comes from and its end.
    map: bool,
    nodes: Vec<(Rect, usize)>,
    wire: Option<(usize, (f32, f32))>,
    /// Strips whose faders move together, whether heads touched join them, and their levels as one was taken.
    pub(super) linked: Vec<usize>,
    /// The strips armed for recording, by id, so each stays armed wherever it is moved.
    armed: Vec<u16>,
    linking: bool,
    taken: Vec<(usize, f32)>,
    /// The other mix COMPARE swaps in.
    other: Option<Vec<Strip>>,
    copied: Option<[Insert; SLOTS]>,
    pub(super) ask: Option<Ask>,
    /// The slots by hand, and the strips where there are many.
    pub(super) hand: Hand,
    pub(super) many: Many,
    /// How far each pane is scrolled, where it was when a finger took it, and where it was drawn.
    pub(super) at: [(f32, f32); PANES],
    was: (f32, f32),
    pub(super) panes: [Rect; PANES],
    pub(super) auto: Option<Box<Auto>>,
    job: Option<(Task, Measured)>,
    pub(super) report: Option<Report>,
    /// The song the master is brought to sound like: its name and what was measured of it.
    reference: Option<(String, Report)>,
    pub(super) target: usize,
    pub(super) follow: super::mixer_follow::Page,
    /// What the LEVEL page draws: the spectrum, the wave or the stereo field.
    view: u8,
}

impl Desk {
    /// Whether it moves by itself: something worked out, or something carried that scrolls what it is over.
    pub fn busy(&self) -> bool {
        let auto = self.auto.as_ref().is_some_and(|a| a.busy());
        self.job.is_some() || auto || self.hand.carrying() || self.many.carrying()
    }
}

/// A fader's place (0 at the bottom stop, 1 at the top) for a gain, on a decibel taper.
pub fn taper(gain: f32) -> f32 {
    if gain <= 0.0 { 0.0 } else { ((20.0 * gain.log10() - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0) }
}

/// The gain at a fader's place.
pub fn gain(u: f32) -> f32 {
    if u <= 0.0 { 0.0 } else { 10f32.powf((u.min(1.0) * -FLOOR_DB + FLOOR_DB) / 20.0) }
}

/// Where a level in dB sits on a meter, 0 to 1, with -60 dB at the bottom and +6 at the top.
fn meter_at(db: f32) -> f32 {
    ((db + 60.0) / 66.0).clamp(0.0, 1.0)
}

/// Strip `i`'s colour: its own, else the accent for the master and the palette walked round for the rest.
pub(super) fn tint_of(i: usize, st: &Strip) -> u32 {
    match st.colour {
        0 if i == 0 => SUGAR,
        0 => look::hue(i - 1),
        c => rgb(COLOURS[usize::from(c) % COLOURS.len()]),
    }
}

/// `r` cut to `room`; None when less than a sliver of it is left to touch.
pub(super) fn cut(r: Rect, room: Rect) -> Option<Rect> {
    let (x, y) = (r.x.max(room.x), r.y.max(room.y));
    let (w, h) = ((r.x + r.w).min(room.x + room.w) - x, (r.y + r.h).min(room.y + room.h) - y);
    (w >= S2 && h >= S2).then(|| Rect::new(x, y, w, h))
}

pub(super) fn touch(s: &mut State, r: Rect, room: Rect, t: Cr) {
    if let Some(r) = cut(r, room) {
        hit(s, r, Target::Create(t));
    }
}

/// A small switch, solid in its role's colour when on.
pub(super) fn toggle(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, tint: u32, t: Cr) {
    let look = if on { kit::Look::Main(tint) } else { kit::Look::Plain };
    let (d, ink) = kit::face(p, s, Rect::new(r.x, r.y + 2.0, r.w, r.h - 4.0), look, Target::Create(t));
    kit::centred(p, d, Style { colour: ink, ..kit::LABEL }, label);
    hit(s, r, Target::Create(t));
}

/// A strip's meter: a bar a side in a dark well, the peak in green, amber over -12 dB and red over -3, the RMS
/// brighter inside it, the held peak as a line, and a light over it once it went over.
pub(super) fn meter(p: &mut Painter, r: Rect, m: Meter) {
    let db = |g: f32| if g <= 1e-5 { -120.0 } else { 20.0 * g.log10() };
    let w = (r.w - 1.0) * 0.5;
    for side in 0..2 {
        let x = r.x + side as f32 * (w + 1.0);
        p.rect(x, r.y, w, r.h, 1.0, kit::INK0);
        let (top, rms) = (meter_at(db(m.peak[side])), meter_at(db(m.rms[side])));
        for (lo, hi, c) in
            [(0.0, meter_at(-12.0), SAFE), (meter_at(-12.0), meter_at(-3.0), HOT), (meter_at(-3.0), 1.0, OVER)]
        {
            for (to, ink) in [(top, fade(c, 0x90)), (rms.min(top), c)] {
                let h = (to.min(hi) - lo).max(0.0) * r.h;
                if h > 0.0 {
                    p.rect(x, r.y + r.h * (1.0 - lo) - h, w, h, 0.0, ink);
                }
            }
        }
        if m.held[side] > 1e-4 {
            let y = r.y + r.h * (1.0 - meter_at(db(m.held[side])));
            p.rect(x, y - 1.0, w, 2.0, 0.0, if m.held[side] >= 1.0 { OVER } else { TEXT });
        }
    }
    if m.over {
        p.rect(r.x, r.y - 5.0, r.w, 3.0, 1.5, OVER);
    }
}

fn strip_id(i: usize, index: u8) -> ParamId {
    ParamId::new(i as u16, Slot::Strip, index)
}

impl Create {
    /// Each frame: the meters from the studio playing, and a measure finished.
    pub(super) fn desk_tick(&mut self, s: &mut State) {
        let n = self.project.strips.len();
        self.desk.meters.resize(n, Meter::default());
        self.desk.strip = self.desk.strip.min(n - 1);
        let mut levels = std::mem::take(&mut self.desk.levels);
        match &self.live {
            Some(live) if live.playing() => live.levels(&mut levels),
            _ => levels.clear(),
        }
        let now = crate::clock::now();
        let dt = self.desk.moved.replace(now).map_or(0.0, |t| (now - t).as_secs_f32().min(0.25));
        let plays = self.live.as_ref().is_some_and(Live::playing);
        if plays && !std::mem::replace(&mut self.desk.played, plays) {
            self.desk.meters.iter_mut().for_each(Meter::clear);
        }
        self.desk.played = plays;
        let hold = HOLDS[self.desk.hold].1;
        for (i, m) in self.desk.meters.iter_mut().enumerate() {
            m.take(levels.get(i).copied().unwrap_or_default(), dt, hold);
        }
        self.desk.levels = levels;
        self.automix_tick(s);
        let Some((_, job)) = &self.desk.job else { return };
        let Some(done) = job.lock().ok().and_then(|mut g| g.take()) else { return };
        self.desk.job = None;
        match done {
            Done::Measured(report) => self.desk.report = Some(report),
            Done::Mastered(chain, volume, report) => {
                self.edit();
                let m = &mut self.project.strips[0];
                m.inserts = std::array::from_fn(|k| chain.get(k).copied().unwrap_or_else(|| Insert::new(0)));
                (m.volume, m.fx_off) = (volume, false);
                say(s, format!("Mastered: {:.1} LUFS, peak {:.1} dBTP", report.integrated, report.true_peak));
                self.desk.report = Some(report);
            }
            Done::Reference(name, report) => {
                say(s, format!("{name}: {:.1} LUFS. Auto master now aims for its sound", report.integrated));
                self.desk.reference = Some((name, report));
            }
            Done::Bounced(id, made, of) => self.put_bounce(s, id, made, of),
            Done::Failed(why) => say(s, why),
        }
    }

    /// The chosen strip, always one there is.
    fn chosen(&self) -> usize {
        self.desk.strip.min(self.project.strips.len() - 1)
    }

    pub(super) fn mix_press(&mut self, s: &mut State, m: Mx) {
        let i = self.chosen();
        match m {
            // A head is chosen as the finger lifts, so that one dragged scrolls the strips instead.
            Mx::Pick(_) => self.desk.was = self.desk.at[usize::from(STRIPS)],
            Mx::Ground(n) => self.desk.was = self.desk.at[usize::from(n)],
            // A cell can be dragged for its send's level.
            Mx::Cross(row, to) => {
                let from = row.checked_sub(self.project.channels.len()).map(|f| f + 1);
                let send = from.and_then(|f| self.project.strips[f].sends.iter().find(|x| x.to == to));
                if let Some(v) = send.map(|x| x.level) {
                    self.edit();
                    self.grab = Some(Grab::Level(v));
                }
            }
            Mx::Feed(to) => {
                let k = self.project.strips[i].sends.iter().position(|x| x.to == to);
                self.edit();
                if let Some(k) = k {
                    self.grab = Some(Grab::Level(self.project.strips[i].sends[k].level));
                }
            }
            Mx::Add => self.strip_added(),
            Mx::All => self.strips_all(s),
            Mx::Tidy => self.strips_tidy(s),
            Mx::Overview => self.map_go(self.tap.0),
            Mx::Routes => self.desk.routes ^= true,
            Mx::Map => {
                self.desk.map ^= true;
                self.desk.at[usize::from(GRID_PANE)] = (0.0, 0.0);
            }
            Mx::Node(_) => self.desk.wire = None,
            Mx::Link => {
                self.desk.linking ^= true;
                self.desk.linked.clear();
                if self.desk.linking {
                    self.desk.linked.push(i);
                }
            }
            Mx::Compare => {
                let now = self.project.strips.clone();
                match self.desk.other.take() {
                    Some(other) if other.iter().map(|x| x.id).eq(now.iter().map(|x| x.id)) => {
                        self.edit();
                        self.project.strips = other;
                        say(s, "The other mix".into());
                    }
                    // A strip added, moved or removed since: the two no longer match, so the comparison starts again.
                    _ => say(s, "This mix kept: change it, then Compare swaps the two".into()),
                }
                self.desk.other = Some(now);
            }
            Mx::Shut => self.desk.open = false,
            Mx::Tab(n) => {
                (self.desk.tab, self.desk.ask) = (n, None);
                self.desk.at[usize::from(SIDE)].1 = 0.0;
            }
            Mx::Slot(_) | Mx::Row(..) => {
                self.desk.was = self.desk.at[usize::from(SIDE)];
                self.slot_press();
            }
            Mx::SlotOn(k) => self.slot_switch(i, k),
            Mx::Lamp(i, k) => self.slot_switch(i, k),
            Mx::Fill => self.slot_add(s, i),
            Mx::Plus(i) => self.slot_add(s, i),
            Mx::Act(a) => self.slot_act(s, a),
            Mx::ActShut => {
                self.slot_menu_shut();
            }
            Mx::Pre(k) => {
                self.edit();
                if let Some(x) = self.project.strips[i].sends.get_mut(usize::from(k)) {
                    x.pre ^= true;
                }
            }
            Mx::Unsend(k) => self.unsend(i, usize::from(k)),
            Mx::Ask(what) => {
                self.desk.ask = (self.desk.ask != Some(what)).then_some(what);
                // Asked for from the bar over the strips, its list opens the column.
                self.desk.open |= self.desk.ask == Some(Ask::Mixes);
                self.desk.at[usize::from(SIDE)].1 = 0.0;
            }
            Mx::To(to) => match self.desk.ask.take() {
                Some(Ask::Output) => {
                    self.edit();
                    if to != NOWHERE && self.project.strips[to].group != Group::No {
                        // Into a group it goes to stand with the rest of it.
                        let id = self.project.strips[i].id;
                        self.project.join_group(i, to);
                        self.desk.linked.clear();
                        self.desk.strip = self.project.strips.iter().position(|x| x.id == id).unwrap_or(i);
                    } else {
                        self.project.strips[i].output = to;
                    }
                }
                Some(Ask::Send) => self.send_to(i, to),
                Some(Ask::Duck) => self.duck_under(s, i, to),
                Some(Ask::Effect(k)) => self.slot_send(s, (i, k), to),
                Some(Ask::Mixes) => {}
                None => {}
            },
            Mx::Keys(t) => self.keyed_press(t),
            Mx::Mixes(t) => self.mixes_press(s, t),
            Mx::Arm(k) => self.arm(s, k),
            Mx::Group(t) => self.group_press(s, t),
            Mx::InStep => {
                self.edit();
                self.project.compensate ^= true;
            }
            Mx::Hold => {
                self.desk.hold = (self.desk.hold + 1) % HOLDS.len();
                self.desk.meters.iter_mut().for_each(|m| m.rest = [HOLDS[self.desk.hold].1; 2]);
            }
            Mx::Flip | Mx::Swap | Mx::FxOff => {
                self.edit();
                let st = &mut self.project.strips[i];
                *match m {
                    Mx::Flip => &mut st.flip,
                    Mx::Swap => &mut st.swap,
                    _ => &mut st.fx_off,
                } ^= true;
            }
            Mx::Colour(c) => {
                self.edit();
                self.project.strips[i].colour = c;
            }
            Mx::Do(t) => self.strip_tool(s, i, t),
            Mx::Loud(n) => self.loud_press(s, n),
            Mx::Follow(t) => self.follow_press(s, i, t),
            Mx::Auto(t) => self.automix_press(s, t),
        }
    }

    fn strip_tool(&mut self, s: &mut State, i: usize, t: Tool) {
        let last = self.project.strips.len() - 1;
        match t {
            Tool::Clone => {
                self.edit();
                self.desk.strip = self.project.clone_strip(i);
            }
            Tool::Remove if i > 0 => {
                self.edit();
                self.project.remove_strip(i);
                self.desk.linked.clear();
                self.desk.strip = i.min(last - 1);
            }
            Tool::Left if i > 1 => self.shift_strip(i, i - 1),
            Tool::Right if i > 0 && i < last => self.shift_strip(i, i + 1),
            Tool::Copy => {
                self.desk.copied = Some(self.project.strips[i].inserts);
                say(s, format!("The effects of {} copied", self.project.strips[i].name));
            }
            Tool::Paste => {
                if let Some(fx) = self.desk.copied {
                    self.edit();
                    self.project.strips[i].inserts = fx;
                    self.project.settle_keys(i);
                }
            }
            Tool::Bounce if i > 0 => self.bounce_strip(s, i),
            // The master stays first and is always there.
            Tool::Remove | Tool::Left | Tool::Right | Tool::Bounce => {}
        }
    }

    pub(super) fn shift_strip(&mut self, from: usize, to: usize) {
        self.edit();
        let id = |&k: &usize| self.project.strips.get(k).map(|s| s.id);
        let linked: Vec<u16> = self.desk.linked.iter().filter_map(id).collect();
        self.project.move_strip(from, to);
        let strips = &self.project.strips;
        self.desk.linked = linked.iter().filter_map(|id| strips.iter().position(|s| s.id == *id)).collect();
        self.desk.strip = to;
    }

    /// Strip `i` sent to `to` as well as to its output, at first a little under full.
    fn send_to(&mut self, i: usize, to: usize) {
        if self.project.can_route(i, to) && !self.project.strips[i].sends.iter().any(|x| x.to == to) {
            self.edit();
            self.project.strips[i].sends.push(SendTo { to, level: 0.8, pre: false });
        }
    }

    fn unsend(&mut self, i: usize, k: usize) {
        if k < self.project.strips[i].sends.len() {
            self.edit();
            self.project.remove_send(i, k);
        }
    }

    /// A crossing of the grid tapped: a channel plays into that strip; a strip sends there, then has its output
    /// there, then neither.
    fn cross(&mut self, row: usize, to: usize) {
        let nc = self.project.channels.len();
        if row < nc {
            self.edit();
            self.project.channels[row].strip = to;
            return;
        }
        let i = row - nc + 1;
        let st = &self.project.strips[i];
        if st.output == to {
            self.edit();
            self.project.strips[i].output = NOWHERE;
        } else if let Some(k) = st.sends.iter().position(|x| x.to == to) {
            self.unsend(i, k);
            self.project.strips[i].output = to;
        } else {
            self.send_to(i, to);
        }
    }

    /// A strip's fader taken: the strips linked with it come along by as many decibels.
    pub(super) fn fader_press(&mut self, i: usize) {
        self.edit();
        let mut all = vec![i];
        if self.desk.linked.contains(&i) {
            let there = 0..self.project.strips.len();
            all.extend(self.desk.linked.iter().copied().filter(|k| *k != i && there.contains(k)));
        }
        self.desk.taken = all.into_iter().map(|k| (k, self.project.strips[k].volume)).collect();
        self.grab = Some(Grab::Level(self.project.strips[i].volume));
    }

    pub(super) fn fader_drag(&mut self, dy: f32) {
        let by = -dy / 180.0 * self.fine();
        for &(k, v) in &self.desk.taken {
            if let Some(st) = self.project.strips.get_mut(k) {
                st.volume = gain(taper(v) + by);
            }
        }
    }

    pub(super) fn mix_drag(&mut self, m: Mx, x: f32, y: f32) {
        let (dx, dy) = (x - self.tap.0, y - self.tap.1);
        let pane = match m {
            Mx::Pick(k) => (!self.strip_drag(k, (x, y))).then_some(STRIPS),
            Mx::Slot(k) => (!self.slot_drag((self.chosen(), k), (x, y))).then_some(SIDE),
            // On its strip only a pointer has it, which carries it.
            Mx::Row(i, k) => {
                self.slot_drag((i, k), (x, y));
                return;
            }
            Mx::Overview => return self.map_go(x),
            Mx::Ground(n) => Some(n),
            _ => None,
        };
        if let Some(n) = pane {
            self.desk.at[usize::from(n)] = ((self.desk.was.0 - dx).max(0.0), (self.desk.was.1 - dy).max(0.0));
            return;
        }
        if let Mx::Node(n) = m {
            return self.wire_drag(n, x, y);
        }
        let i = self.chosen();
        match (m, self.grab) {
            (Mx::Follow(t), Some(Grab::Level(v))) => self.follow_drag(i, t, v, dx),
            (Mx::Feed(to), Some(Grab::Level(v))) => self.send_level(i, to, v - dy / 120.0),
            (Mx::Cross(row, to), Some(Grab::Level(v))) => {
                self.send_level(row + 1 - self.project.channels.len(), to, v - dy / 120.0);
            }
            _ => {}
        }
    }

    fn send_level(&mut self, i: usize, to: usize, v: f32) {
        if let Some(x) = self.project.strips[i].sends.iter_mut().find(|x| x.to == to) {
            x.level = v.clamp(0.0, 1.0);
        }
    }

    /// Whether holding `m`, or a right click on it, does something of its own.
    pub(super) fn mix_holds(m: Mx) -> bool {
        matches!(m, Mx::Pick(_) | Mx::Slot(_) | Mx::Row(..) | Mx::SlotOn(_) | Mx::Lamp(..))
    }

    pub(super) fn mix_hold(&mut self, s: &State, m: Mx, at: (f32, f32)) {
        self.grab = None;
        let i = self.chosen();
        match m {
            Mx::Pick(k) => self.strip_hold(s, k, at),
            Mx::Slot(k) => self.slot_hold(s, (i, k), m, at),
            Mx::Row(i, k) => self.slot_hold(s, (i, k), m, at),
            // Pressed, the light was switched: held, it is as it was, and its knob's menu opens.
            Mx::SlotOn(k) | Mx::Lamp(_, k) => {
                let i = if let Mx::Lamp(i, _) = m { i } else { i };
                self.slot_switch(i, k);
                self.knob_menu(s, Cr::Mix(m), light_of(i, k));
            }
            _ => {}
        }
    }

    /// A finger lifted off `m`; `still` when it never moved.
    pub(super) fn mix_release(&mut self, s: &mut State, m: Mx, still: bool) {
        self.grab = None;
        let i = self.chosen();
        match m {
            Mx::Pick(k) if self.strip_release(k) => {}
            Mx::Slot(k) => self.slot_release(s, (i, k), m, still),
            Mx::Row(i, k) => self.slot_release(s, (i, k), m, still),
            Mx::Overview if still => self.map_pick(self.tap.0),
            Mx::Pick(k) if still => {
                if self.desk.linking {
                    match self.desk.linked.iter().position(|&x| x == k) {
                        Some(at) => drop(self.desk.linked.remove(at)),
                        None => self.desk.linked.push(k),
                    }
                }
                // Tapped again, the chosen strip's name is typed anew.
                (self.desk.strip, self.desk.open, self.desk.ask) = (k, true, None);
                if let Some(m) = self.desk.meters.get_mut(k) {
                    m.clear();
                }
            }
            Mx::Feed(to) if still => match self.project.strips[i].sends.iter().position(|x| x.to == to) {
                Some(k) => self.project.remove_send(i, k),
                None => self.send_to(i, to),
            },
            Mx::Cross(row, to) if still => self.cross(row, to),
            Mx::Node(n) => self.wire_drop(n),
            _ => {}
        }
    }

    /// A wheel over the mixer: turns what it stands over with Ctrl, else scrolls the pane there.
    pub(super) fn mix_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        let Some(n) = self.desk.panes.iter().rposition(|r| r.hit(x, y)) else { return false };
        let at = &mut self.desk.at[n];
        if n == usize::from(STRIPS) {
            at.0 = (at.0 - dy).max(0.0);
        } else {
            at.1 = (at.1 - dy).max(0.0);
        }
        true
    }

    /// The mixer's keys: the strip beside chosen by the arrows, muted by M, soloed by S, routed by R, removed by
    /// Delete, moved by Alt and an arrow.
    pub(super) fn mix_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        let i = self.chosen();
        match key {
            Key::Left if m.alt => self.strip_tool(s, i, Tool::Left),
            Key::Right if m.alt => self.strip_tool(s, i, Tool::Right),
            Key::Left => self.desk.strip = self.beside(false),
            Key::Right => self.desk.strip = self.beside(true),
            Key::Char('g') if m.ctrl && m.shift => self.group_press(s, groups::Gp::Part),
            Key::Char('g') if m.ctrl => self.group_press(s, groups::Gp::Make),
            Key::Up | Key::Down => {
                let by = if key == Key::Up { 1.0 } else { -1.0 } / 60.0;
                self.fader_press(i);
                self.fader_drag(-by * 180.0);
                self.grab = None;
            }
            Key::Char('m') if !m.ctrl => self.press(s, Cr::StripMute(i)),
            Key::Char('s') if !m.ctrl => self.press(s, Cr::StripSolo(i)),
            Key::Char('r') if !m.ctrl => self.mix_press(s, Mx::Routes),
            Key::Char('c') if m.ctrl => self.strip_tool(s, i, Tool::Copy),
            Key::Char('v') if m.ctrl => self.strip_tool(s, i, Tool::Paste),
            Key::Char('d') if m.ctrl => self.strip_tool(s, i, Tool::Clone),
            Key::Delete => self.strip_tool(s, i, Tool::Remove),
            Key::Enter => self.mix_press(s, Mx::Fill),
            Key::Escape => return self.slot_menu_shut(),
            _ => return self.far_key(key),
        }
        true
    }

    /// Runs `work` off the screen's thread; what it gives is taken up by [`Create::desk_tick`].
    fn start_task(&mut self, task: Task, work: impl FnOnce() -> Done + Send + 'static) {
        let slot = Measured::default();
        let put = slot.clone();
        std::thread::spawn(move || {
            let done = work();
            if let Ok(mut g) = put.lock() {
                *g = Some(done);
            }
        });
        self.desk.job = Some((task, slot));
    }

    /// Plays the song through strip `i` into an audio file, off the screen's thread: what arming the
    /// strip and recording it would give, without the wait.
    fn bounce_strip(&mut self, s: &mut State, i: usize) {
        if self.desk.busy() {
            return say(s, "One thing at a time: the mixer is still at work".into());
        }
        if self.project.clips.is_empty() {
            return say(s, "Put something on the song first: its strips are made into audio from there".into());
        }
        let Some(dir) = crate::create::projects_dir().map(|d| d.join("bounces")) else { return };
        // A bar past the song's end, for echoes to ring out.
        let len = self.project.song_steps() + self.project.bar_steps();
        let of = (len, self.arrangement_open());
        let mut p = self.whole();
        // Played for itself, whichever strip is soloed and were it muted.
        p.strips[i].mute = false;
        p.strips.iter_mut().for_each(|st| st.solo = false);
        p.clips = p.clips.iter().filter(|c| p.plays(c)).cloned().collect();
        let (id, name) = (p.engine_ids().1[i], p.strips[i].name.clone());
        say(s, format!("Making {name} into audio..."));
        self.start_task(Task::Bounce, move || {
            match super::playlist_do::render_bounce(&p, Some(i), (0, len), &dir, &name) {
                Ok(made) => Done::Bounced(id, made, of),
                Err(why) => Done::Failed(why),
            }
        });
    }

    /// Puts what strip `id` put out on the song, through a strip that stands in for it: the mix stays as it was.
    fn put_bounce(&mut self, s: &mut State, id: u16, (path, gain): (PathBuf, f32), (len, home): (u32, Home)) {
        let strip = self.project.engine_ids().1.iter().position(|&n| n == id);
        let (Some(i), Some(arrangement)) = (strip, self.arrangement_at(home)) else {
            return say(s, format!("What it was made for is gone: the sound is {}", path.display()));
        };
        let was = self.project.strips[i].name.clone();
        let name = format!("{was} audio");
        self.edit();
        let new = self.project.stand_in(i, &name);
        self.in_arrangement(arrangement, |c| {
            let track = c.free_track(0, len);
            c.project.clips.push(Clip { name: name.clone(), gain, ..Clip::new(track, 0, len, Kind::Audio(path)) });
            c.project.track_mut(track).strip = new;
        });
        self.desk.linked.clear();
        self.desk.strip += usize::from(self.desk.strip >= new);
        say(s, format!("{name} is on the song now, through a strip of its own; {was} is muted"));
    }

    /// What the master is measured on: the song, or the open pattern while there is no song.
    pub(super) fn measured_part(&self) -> What {
        if self.project.clips.is_empty() { What::Pattern(self.pattern) } else { What::Song }
    }

    fn analyze(&mut self) {
        let (project, what) = (self.whole(), self.measured_part());
        self.start_task(Task::Measure, move || Done::Measured(measured(&project, what)));
    }

    /// Masters the song: a chain worked out from the mix as it reaches a bare master, then heard through and
    /// corrected until it is as loud as the target.
    fn master(&mut self) {
        let (mut project, what) = (self.whole(), self.measured_part());
        let target = TARGETS[self.desk.target];
        let reference = self.desk.reference.as_ref().map(|r| r.1.clone());
        self.start_task(Task::Master, move || {
            let bare = &mut project.strips[0];
            (bare.inserts, bare.volume) = ([Insert::new(0); SLOTS], 1.0);
            let mut made = Mastering::new(&measured(&project, what), reference.as_ref(), target);
            let mut report = None;
            for pass in 0..=PASSES {
                if let Some(report) = &report {
                    made.settle(report, target);
                }
                let m = &mut project.strips[0];
                for (slot, spec) in m.inserts.iter_mut().zip(&made.inserts) {
                    *slot = insert_of(spec);
                }
                m.volume = 10f32.powf(made.gain_db / 20.0);
                let got = measured(&project, what);
                let near = (got.integrated - target).abs() < 0.2;
                report = Some(got);
                if near || pass == PASSES {
                    break;
                }
            }
            let m = &project.strips[0];
            match report {
                Some(report) => Done::Mastered(m.inserts.to_vec(), m.volume, report),
                None => Done::Failed("There is nothing to master yet".into()),
            }
        });
    }

    /// The library song picked in the browser measured, for the master to sound like; one already there let go.
    fn take_reference(&mut self, s: &mut State) {
        if self.desk.reference.take().is_some() {
            return say(s, "No reference: the master is brought to an even balance".into());
        }
        let Some((name, path)) = self.picked.clone() else {
            return say(
                s,
                "Pick a song in the browser's Library, then Reference makes the master sound like it".into(),
            );
        };
        say(s, format!("Listening to {name}"));
        self.start_task(Task::Reference, move || match sugar_decode::file(&path) {
            Ok(t) => {
                let (l, r): (Vec<f32>, Vec<f32>) = t.frames.iter().map(|f| (f[0], f[1])).unzip();
                Done::Reference(name, loudness::measure(&l, &r, t.rate as f32))
            }
            Err(e) => Done::Failed(format!("{name} would not open: {e}")),
        });
    }

    /// An equalizer on the master toward the reference, or an even balance, from what was last measured.
    fn even_out(&mut self, s: &mut State) {
        let Some(report) = &self.desk.report else { return self.analyze() };
        let reference = self.desk.reference.as_ref().map(|r| &r.1);
        let made = Mastering::new(report, reference, TARGETS[self.desk.target]);
        let Some(eq) = made.inserts.into_iter().find(|e| e.kind == EffectKind::ParamEq) else {
            return say(s, "Balanced already: no equalizer needed".into());
        };
        let eq = insert_of(&eq);
        let slots = &self.project.strips[0].inserts;
        // The equalizer it put in before is replaced; a new one takes the first empty slot.
        let k = slots.iter().position(|x| x.kind == eq.kind).or_else(|| slots.iter().position(Insert::is_empty));
        let Some(k) = k else { return say(s, format!("All {SLOTS} slots of the master are filled")) };
        self.edit();
        self.project.strips[0].inserts[k] = eq;
        self.insert = Some((0, k as u8));
    }

    fn loud_press(&mut self, s: &mut State, n: u8) {
        match n {
            2 => self.desk.target = (self.desk.target + 1) % TARGETS.len(),
            5 => self.desk.view = (self.desk.view + 1) % 3,
            _ if self.desk.job.is_some() => {}
            0 => self.analyze(),
            1 => {
                self.master();
                say(s, format!("Mastering to {} LUFS", TARGETS[self.desk.target]));
            }
            3 => self.even_out(s),
            _ => self.take_reference(s),
        }
    }

    pub(super) fn mixer(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        if let Some((i, k)) = self.insert.filter(|&(i, _)| i < self.project.strips.len()) {
            return self.fx_panel(p, s, r, i, k);
        }
        self.desk.panes = [Rect::default(); PANES];
        self.desk.hand.start();
        if self.desk.auto.is_some() {
            return self.automix_page(p, s, r);
        }
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK1);
        let together = self.desk.linking && self.desk.linked.iter().any(|&i| i > 0);
        let mut tools = vec![
            ("Auto mix", false, Cr::Mix(Mx::Auto(Am::Go))),
            ("Add insert", false, Cr::Mix(Mx::Add)),
            ("Routing", self.desk.routes, Cr::Mix(Mx::Routes)),
            ("Link", self.desk.linking, Cr::Mix(Mx::Link)),
            ("Compare", self.desk.other.is_some(), Cr::Mix(Mx::Compare)),
            ("Mixes", self.desk.ask == Some(Ask::Mixes), Cr::Mix(Mx::Ask(Ask::Mixes))),
            (HOLDS[self.desk.hold].0, false, Cr::Mix(Mx::Hold)),
        ];
        if self.desk.routes {
            tools.insert(3, (if self.desk.map { "As a grid" } else { "As a map" }, false, Cr::Mix(Mx::Map)));
        }
        if together {
            tools.insert(1, ("Group", false, Cr::Mix(Mx::Group(groups::Gp::Make))));
        }
        let head = self.tool_row(p, s, r, &tools).1;
        let r = Rect::new(r.x, r.y + head, r.w, r.h - head);
        self.panes(p, s, r);
        self.strip_over(p, s, r);
        self.slot_over(p, s, r);
    }

    /// The strips or the routing grid, and the chosen strip's column beside or over them.
    fn panes(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let wide = r.w >= SIDE_MIN;
        if !wide && self.desk.open {
            return self.column(p, s, r, true);
        }
        let side = if wide { SIDE_W.min(r.w * 0.4) } else { 0.0 };
        let area = Rect::new(r.x, r.y, r.w - side, r.h);
        if self.desk.routes && self.desk.map {
            self.map(p, s, area);
        } else if self.desk.routes {
            self.routing(p, s, area);
        } else {
            self.strips(p, s, area);
        }
        if wide {
            self.column(p, s, Rect::new(r.x + area.w, r.y, side, r.h), false);
        }
    }

    /// The strips: the master docked at the left, the rest scrolled beside it.
    fn strips(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.desk.panes[usize::from(STRIPS)] = r;
        hit(s, r, Target::Create(Cr::Mix(Mx::Ground(STRIPS))));
        let r = self.strips_room(p, s, r);
        let area = Rect::new(r.x + STRIP_W + S1, r.y, r.w - STRIP_W - S1, r.h);
        let at = self.desk.at[usize::from(STRIPS)].0;
        let shown = self.desk.many.shown.clone();
        let tall = r.h >= TALL;
        let list = if tall { self.list_height() } else { 0.0 };
        let h = r.h - S2 - if tall { CABLES } else { 0.0 };
        self.group_grounds(p, Rect::new(area.x, r.y, area.w, h + S2), &shown, |k| area.x + k as f32 * STRIP_W - at);
        for (k, &i) in shown.iter().enumerate() {
            let x = area.x + k as f32 * STRIP_W - at;
            if x + STRIP_W > area.x && x < area.x + area.w {
                self.strip(p, s, Rect::new(x, r.y + S1, STRIP_W - S1, h), area, i, list);
            }
        }
        let end = area.x + shown.len() as f32 * STRIP_W - at;
        self.after_last(p, s, Rect::new(end, r.y + S1, STRIP_W - S1, h), area);
        if tall {
            self.cables(p, (r, area), at, r.y + S1 + h, &shown);
        }
        // The master over what scrolls under it.
        p.layer();
        p.rect(r.x, r.y, STRIP_W + S1, r.h, 0.0, kit::INK1);
        self.strip(p, s, Rect::new(r.x + S1, r.y + S1, STRIP_W - S1, h), r, 0, list);
        p.rect(r.x + STRIP_W + S1 * 0.5, r.y, 1.0, r.h, 0.0, kit::LINE_SOFT);
        if at > 1.0 {
            p.seam(area.x + S4, r.y, -S4, r.h, fade(0, 0x60), fade(0, 0x60));
        }
    }

    /// A name, or what is typed over it.
    fn name_of(&self, what: Named, name: &str) -> String {
        match &self.naming {
            Some((w, text)) if *w == what => format!("{text}|"),
            _ => name.to_owned(),
        }
    }

    fn strip(&mut self, p: &mut Painter, s: &mut State, r: Rect, room: Rect, i: usize, list: f32) {
        let st = &self.project.strips[i];
        let tint = tint_of(i, st);
        let (chosen, linked) = (i == self.chosen(), self.desk.linking && self.desk.linked.contains(&i));
        let edge = if linked {
            SENDS
        } else if chosen {
            look::mix(kit::INK2, tint, 0.7)
        } else {
            kit::LINE_SOFT
        };
        let ground = look::mix(kit::INK2, tint, if chosen { 0.09 } else { 0.0 });
        p.outlined(r.x, r.y, r.w, r.h, kit::R3, ground, 1.0, edge);
        // Its colour as its lid; a muted strip's goes out.
        let lid = if st.mute { kit::LINE } else { tint };
        p.rect(r.x + kit::R3, r.y + 1.0, r.w - kit::R3 * 2.0, 3.0, 1.5, lid);
        let name = self.name_of(Named::Strip(i), &st.name);
        let ink = if st.mute { kit::TEXT3 } else { TEXT };
        let group = st.group;
        let folds = if group == Group::No { 0.0 } else { TOUCH - S2 };
        let nw = self.strip_number(p, (r.x + S2, r.y + 22.0), i);
        p.text_in(r.x + S2 + nw, r.y + 22.0, r.w - S4 - nw - folds, Style { colour: ink, ..NAME }, &name);
        // Which of its slots are filled, dim where switched off.
        for (k, ins) in st.inserts.iter().enumerate() {
            let c = match (!ins.is_empty(), ins.off || st.fx_off) {
                (true, false) => tint,
                (true, true) => kit::TEXT3,
                _ => kit::LINE,
            };
            p.rect(r.x + S2 + k as f32 * 10.0, r.y + 32.0, 6.0, 6.0, 3.0, c);
        }
        touch(s, Rect::new(r.x, r.y, r.w, HEAD), room, Cr::Mix(Mx::Pick(i)));
        if group != Group::No {
            let b = Rect::new(r.x + r.w - TOUCH, r.y, TOUCH, HEAD);
            let t = Cr::Mix(Mx::Group(groups::Gp::Fold(i)));
            let mark = if group == Group::Folded { kit::Icon::Right } else { kit::Icon::Left };
            let ink = look::mix(tint, TEXT, 0.3 + 0.7 * kit::lift(s, Target::Create(t)));
            kit::icon(p, (b.x + b.w * 0.5, b.y + 18.0), 8.0, mark, ink);
            if cut(b, room).is_some_and(|c| c.w >= TOUCH - 0.5) {
                hit(s, b, Target::Create(t));
            }
        }
        let mut y = r.y + HEAD;
        if let Some(shown) = cut(r, room) {
            self.strip_rows(i, shown, (list > 0.0).then_some(y));
        }
        if list > 0.0 {
            self.strip_slots(p, s, Rect::new(r.x + S2, y, r.w - S4, list - S1), room, i);
            y += list;
        }
        // The fader with its meter on the left; pan, mute, solo and the chosen strip's way here on the right.
        let bottom = r.y + r.h - S2;
        let st = &self.project.strips[i];
        let (volume, pan, mute, solo) = (st.volume, st.pan, st.mute, st.solo);
        let col = Rect::new(r.x + S2, y + S1, TOUCH, bottom - y - S1 - 18.0);
        let rx = r.x + r.w - S2 - TOUCH;
        let shown = Dial { name: "Pan", text: &pan_text(pan), at: (pan + 1.0) * 0.5, tint, centred: true };
        dial(p, s, Rect::new(rx, y, TOUCH, 62.0), room, &shown, strip_id(i, STRIP_PAN));
        let mut ty = y + 64.0;
        for (label, on, c, t) in [("M", mute, MUTED, Cr::StripMute(i)), ("S", solo, SOLOED, Cr::StripSolo(i))] {
            if let Some(b) = cut(Rect::new(rx, ty, TOUCH, TOUCH), room).filter(|b| b.w >= TOUCH) {
                toggle(p, s, b, label, on, c, t);
            }
            ty += TOUCH + 2.0;
        }
        if !chosen && ty + TOUCH <= bottom && rx >= room.x && rx + TOUCH <= room.x + room.w {
            self.feed(p, s, Rect::new(rx, ty, TOUCH, TOUCH), i);
        }
        ty += TOUCH + 2.0;
        if i > 0 && ty + TOUCH <= bottom - 18.0 && rx >= room.x && rx + TOUCH <= room.x + room.w {
            self.arm_button(p, s, Rect::new(rx, ty, TOUCH, TOUCH), i);
        }
        if col.h < TOUCH {
            return;
        }
        self.fader(p, s, col, room, i, volume, tint);
        let text = db_text(volume);
        p.rect(col.x, bottom - 16.0, col.w, 16.0, 4.0, kit::INK0);
        kit::centred(p, Rect::new(col.x, bottom - 16.0, col.w, 16.0), VALUE, &text);
        // Beside it the loudest there was, red once it went over.
        let most = self.desk.meters.get(i).map_or(0.0, |m| m.most);
        if most > 1e-3 && rx >= room.x && rx + TOUCH <= room.x + room.w {
            let ink = if most >= 1.0 { OVER } else { kit::TEXT3 };
            let text = format!("{:+.1}", 20.0 * most.log10());
            kit::centred(p, Rect::new(rx, bottom - 16.0, TOUCH, 16.0), Style { colour: ink, ..kit::CAPTION }, &text);
        }
        if self.desk.many.lifts(i) {
            dim(p, r);
        }
    }

    /// The chosen strip's way to strip `i`: an arrow, lit with its level where it sends, solid where it goes out.
    fn feed(&self, p: &mut Painter, s: &mut State, r: Rect, i: usize) {
        let from = self.chosen();
        let st = &self.project.strips[from];
        let sent = st.sends.iter().find(|x| x.to == i);
        let out = st.output == i && from != 0;
        if sent.is_none() && !out && !self.project.can_route(from, i) {
            return;
        }
        let c = Rect::new(r.x, r.y + S1, r.w, r.h - S2);
        let ink = if out {
            kit::ON_ACCENT
        } else if sent.is_some() {
            SENDS
        } else {
            kit::TEXT3
        };
        let ground = if out { SENDS } else { kit::INK0 };
        p.outlined(c.x, c.y, c.w, c.h, kit::R2, ground, 1.0, if sent.is_some() { SENDS } else { kit::LINE_SOFT });
        if let Some(x) = sent {
            p.rect(c.x + S1, c.y + c.h - 6.0, (c.w - S2) * x.level, 3.0, 1.5, SENDS);
        }
        let (cx, cy) = (c.x + c.w * 0.5, c.y + c.h * 0.42);
        kit::icon(p, (cx, cy), 9.0, kit::Icon::Route, ink);
        hit(s, r, Target::Create(Cr::Mix(Mx::Feed(i))));
    }

    #[allow(clippy::too_many_arguments, reason = "a fader's look is all of these")]
    fn fader(&self, p: &mut Painter, s: &mut State, r: Rect, room: Rect, i: usize, volume: f32, tint: u32) {
        const CAP: f32 = 20.0;
        let track = Rect::new(r.x, r.y + CAP * 0.5, r.w, r.h - CAP);
        let gx = r.x + 18.0;
        // The scale: decibels where the fader puts them.
        for db in [0.0f32, -6.0, -12.0, -24.0, -36.0, -48.0] {
            let y = track.y + track.h * (1.0 - taper(10f32.powf(db / 20.0)));
            let t = format!("{:.0}", db.abs());
            p.text(gx - 5.0 - p.text_width(TINY, &t), y + 3.0, TINY, &t);
            p.rect(gx + 4.0, y, 8.0, 1.0, 0.0, if db == 0.0 { kit::TEXT3 } else { kit::LINE });
        }
        let m = self.desk.meters.get(i).copied().unwrap_or_default();
        meter(p, Rect::new(r.x + r.w - 9.0, track.y, 8.0, track.h), m);
        let t = Cr::Fader(i);
        let push = kit::lift(s, Target::Create(t));
        kit::fader(p, Rect::new(gx - 16.0, track.y, 32.0, track.h), taper(volume), tint, push);
        touch(s, r, room, t);
    }

    /// Under tall strips: the chosen strip's output and sends as cables to where they go, and dimmer what comes in.
    fn cables(&self, p: &mut Painter, (r, area): (Rect, Rect), at: f32, y: f32, shown: &[usize]) {
        let from = self.chosen();
        let x_of = |i: usize| match i {
            0 => r.x + S1 + (STRIP_W - S1) * 0.5,
            _ => {
                // One folded away is stood for by the group it is in.
                let seen =
                    |k: &usize| *k == i || (self.project.is_folded_away(i) && self.project.members(*k).contains(&i));
                let k = shown.iter().position(seen).unwrap_or(0);
                (area.x + (k as f32 + 0.5) * STRIP_W - at).clamp(area.x, area.x + area.w)
            }
        };
        let strips = &self.project.strips;
        let mut ways: Vec<(usize, u32)> = Vec::new();
        for (i, st) in strips.iter().enumerate().skip(1).filter(|x| x.0 != from) {
            if st.output == from || st.sends.iter().any(|x| x.to == from) {
                ways.push((i, kit::LINE));
            }
        }
        if from > 0 {
            ways.extend(strips[from].sends.iter().map(|x| (x.to, SENDS)));
            ways.extend((strips[from].output < strips.len()).then_some((strips[from].output, SUGAR)));
        }
        // Each on its own level, so cables never lie on one another.
        let gap = ((CABLES - S3) / ways.len().max(1) as f32).min(9.0);
        let home = x_of(from);
        for (n, &(to, c)) in ways.iter().enumerate() {
            let ly = y + S1 + (n + 1) as f32 * gap;
            let (a, b) = (home.min(x_of(to)), home.max(x_of(to)));
            p.rect(a, ly, b - a + 2.0, 2.0, 1.0, c);
            p.rect(x_of(to), y, 2.0, ly - y, 1.0, c);
            p.rect(home, y, 2.0, ly - y, 1.0, c);
            p.rect(x_of(to) - 3.0, y - 2.0, 8.0, 6.0, 3.0, c);
        }
    }

    /// Every channel and strip against every strip: who plays into what, and how loud.
    fn routing(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let (nc, ns) = (self.project.channels.len(), self.project.strips.len());
        let rows = nc + ns - 1;
        let cells = Rect::new(r.x + NAMES, r.y + CELL, r.w - NAMES, r.h - CELL);
        self.desk.panes[usize::from(GRID_PANE)] = r;
        hit(s, r, Target::Create(Cr::Mix(Mx::Ground(GRID_PANE))));
        let at = &mut self.desk.at[usize::from(GRID_PANE)];
        at.0 = at.0.min((ns as f32 * CELL - cells.w + S2).max(0.0));
        at.1 = at.1.min((rows as f32 * TOUCH - cells.h + S2).max(0.0));
        let (ax, ay) = *at;
        let shown = |row: usize| {
            let y = cells.y + row as f32 * TOUCH - ay;
            (y + TOUCH > cells.y && y < cells.y + cells.h).then_some(y)
        };
        for row in 0..rows {
            let Some(y) = shown(row) else { continue };
            if row % 2 == 0 {
                p.rect(cells.x, y, cells.w, TOUCH, 0.0, kit::INK2);
            }
            for to in 0..ns {
                let x = cells.x + to as f32 * CELL - ax;
                if x + CELL <= cells.x || x >= cells.x + cells.w {
                    continue;
                }
                let c = Rect::new(x + S1, y + S1, CELL - S2, TOUCH - S2);
                self.crossing(p, c, row, to);
                touch(s, Rect::new(x, y, CELL, TOUCH), cells, Cr::Mix(Mx::Cross(row, to)));
            }
        }
        // The names over what scrolls under them.
        p.layer();
        p.rect(r.x, r.y, NAMES, r.h, 0.0, kit::INK1);
        for row in 0..rows {
            let Some(y) = shown(row) else { continue };
            let (name, tint) = match row.checked_sub(nc) {
                None => (&self.project.channels[row].name, look::hue(row)),
                Some(k) => (&self.project.strips[k + 1].name, tint_of(k + 1, &self.project.strips[k + 1])),
            };
            p.rect(r.x + S2, y + S3, 4.0, TOUCH - S3 * 2.0, 2.0, tint);
            p.text_in(r.x + S4 + S1, y + TOUCH * 0.5 + 4.0, NAMES - S4 - S3, NAME, name);
            if row == nc {
                p.rect(r.x, y, r.w, 1.0, 0.0, kit::LINE);
            }
        }
        p.layer();
        p.rect(r.x, r.y, r.w, CELL, 0.0, kit::INK1);
        for (to, st) in self.project.strips.iter().enumerate() {
            let x = cells.x + to as f32 * CELL - ax;
            if x < cells.x - 1.0 || x >= cells.x + cells.w {
                continue;
            }
            p.rect(x + S1, r.y + CELL - 6.0, CELL - S2, 3.0, 1.5, tint_of(to, st));
            p.text_in(x + S1, r.y + CELL - S4, CELL - S1, VALUE, &st.name);
        }
        p.text_in(
            r.x + S2,
            r.y + 16.0,
            r.w - S4,
            SMALL,
            "Tap for a send, again for the output, again for neither; drag a send for its level",
        );
        // The headings' ground takes touches meant for no cell.
        hit(s, Rect::new(r.x, r.y, r.w, CELL), Target::Create(Cr::Mix(Mx::Ground(GRID_PANE))));
        hit(s, Rect::new(r.x, r.y, NAMES, r.h), Target::Create(Cr::Mix(Mx::Ground(GRID_PANE))));
    }

    /// One crossing: empty, impossible, a send as high as its level, or the output solid.
    fn crossing(&self, p: &mut Painter, c: Rect, row: usize, to: usize) {
        let nc = self.project.channels.len();
        if row < nc {
            let on = self.project.channels[row].strip == to;
            p.rect(c.x, c.y, c.w, c.h, kit::R2, if on { look::hue(row) } else { kit::INK0 });
            if self.keys_into(Ear::Channel(row), to) {
                keys::crossing_mark(p, c);
            }
            return;
        }
        let i = row - nc + 1;
        let st = &self.project.strips[i];
        let sent = st.sends.iter().find(|x| x.to == to);
        if st.output == to {
            p.rect(c.x, c.y, c.w, c.h, kit::R2, SUGAR);
            kit::centred(p, c, Style { colour: kit::ON_ACCENT, ..VALUE }, "Out");
        } else if let Some(x) = sent {
            p.outlined(c.x, c.y, c.w, c.h, kit::R2, kit::INK0, 1.0, SENDS);
            let h = (c.h - 2.0) * x.level;
            p.rect(c.x + 1.0, c.y + c.h - 1.0 - h, c.w - 2.0, h, kit::R2, fade(SENDS, 0x70));
            kit::centred(p, c, VALUE, &db_text(x.level));
        } else if self.project.can_route(i, to) {
            p.rect(c.x, c.y, c.w, c.h, kit::R2, kit::INK0);
        } else {
            p.rect(c.x + c.w * 0.5 - 4.0, c.y + c.h * 0.5 - 1.0, 8.0, 2.0, 1.0, kit::LINE);
        }
        if self.keys_into(Ear::Strip(i), to) {
            keys::crossing_mark(p, c);
        }
    }

    /// The chosen strip's column; `over` the strips where there is no room beside them.
    fn column(&mut self, p: &mut Painter, s: &mut State, r: Rect, over: bool) {
        let i = self.chosen();
        p.layer();
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK2);
        p.rect(r.x, r.y, 1.0, r.h, 0.0, kit::LINE_SOFT);
        let r = Rect::new(r.x + S2, r.y, r.w - S4, r.h);
        let two = r.h >= TWO;
        let names = ["Effects", "Routes", "Strip", "Follow", "Level"];
        let names = &names[..if two { 4 } else { 5 }];
        self.desk.tab = self.desk.tab.min(names.len() as u8 - 1);
        let loud = if two { 380.0 } else { 0.0 };
        // The room under the tabs is drawn first: what scrolls slides under them.
        let named = if two || over { 40.0 } else { 0.0 };
        let head = named + TOUCH + S1;
        let room = Rect::new(r.x, r.y + head, r.w, r.h - head - loud);
        self.desk.panes[usize::from(SIDE)] = room;
        hit(s, room, Target::Create(Cr::Mix(Mx::Ground(SIDE))));
        let off = self.desk.at[usize::from(SIDE)].1;
        let at = Rect::new(room.x, room.y + S1 - off, room.w, room.h - S1);
        let end = match (self.desk.ask, self.desk.tab) {
            (Some(Ask::Mixes), _) => self.mix_list(p, s, at, room),
            (Some(what), _) => self.pick_strip(p, s, at, room, i, what),
            (None, 0) => self.slots(p, s, at, room, i),
            (None, 1) => self.routes(p, s, at, room, i),
            (None, 2) => self.strip_page(p, s, at, room, i),
            (None, 3) => self.follow_page(p, s, at, room, i),
            _ => {
                self.loudness_panel(p, s, Rect::new(room.x, room.y + S1, room.w, room.h - S2));
                room.y
            }
        };
        let most = (end + off - room.y - room.h + S2).max(0.0);
        self.desk.at[usize::from(SIDE)].1 = off.min(most);
        p.layer();
        p.rect(r.x - 1.0, r.y, r.w + 2.0, head, 0.0, kit::INK2);
        if named > 0.0 {
            let st = &self.project.strips[i];
            p.rect(r.x + S1, r.y + S3, 4.0, 18.0, 2.0, tint_of(i, st));
            let name = self.name_of(Named::Strip(i), &st.name);
            p.text_in(r.x + S4, r.y + 26.0, r.w - 100.0, kit::TITLE, &name);
            hit(s, Rect::new(r.x, r.y - S1, r.w - 90.0, TOUCH), Target::Create(Cr::Rename(Named::Strip(i))));
            if over {
                chip(p, s, Rect::new(r.x + r.w - 84.0, r.y + S1, 84.0, TOUCH - S1), "Strips", false, Cr::Mix(Mx::Shut));
            }
        }
        let bar = Rect::new(r.x, r.y + named + S1, r.w, TOUCH - S1);
        let on = usize::from(self.desk.tab);
        kit::tabs(p, s, bar, names, (on, on as f32), |n| Target::Create(Cr::Mix(Mx::Tab(n as u8))));
        if two {
            let y = r.y + r.h - loud;
            p.rect(r.x - S2, y, r.w + S4, loud, 0.0, kit::INK2);
            p.rect(r.x - S2, y, r.w + S4, 1.0, 0.0, kit::LINE_SOFT);
            self.loudness_panel(p, s, Rect::new(r.x, y + S2, r.w, loud - S4));
        }
    }

    /// Shows what strip `i` follows.
    pub(super) fn show_follow_page(&mut self, i: usize) {
        (self.section, self.insert) = (super::MIXER, None);
        (self.desk.strip, self.desk.tab, self.desk.open, self.desk.ask) = (i, 3, true, None);
        self.desk.at[usize::from(SIDE)].1 = 0.0;
    }

    #[cfg(test)]
    pub(super) fn scroll_column(&mut self, to: f32) {
        (self.desk.tab, self.desk.open) = (3, true);
        self.desk.at[usize::from(SIDE)].1 = to;
    }

    /// A button that scrolls with its pane: drawn while any of it shows.
    pub(super) fn wide_button(&self, p: &mut Painter, s: &mut State, b: Rect, room: Rect, label: &str, t: Cr) {
        if cut(b, room).is_none() {
            return;
        }
        let down = s.lit(Target::Create(t));
        p.outlined(b.x, b.y, b.w, b.h, kit::R2, if down { kit::INK4 } else { kit::INK3 }, 1.0, kit::LINE);
        kit::centred(p, b, Style { colour: TEXT, ..kit::LABEL }, label);
        touch(s, b, room, t);
    }

    /// Where the chosen strip goes: its output, its sends with their levels, and what plays into it.
    fn routes(&mut self, p: &mut Painter, s: &mut State, r: Rect, room: Rect, i: usize) -> f32 {
        let strips = &self.project.strips;
        let st = &strips[i];
        let mut y = r.y;
        if i > 0 {
            let to = strips.get(st.output).map_or("nowhere", |t| t.name.as_str());
            let label = format!("Output:  {to}");
            self.wide_button(p, s, Rect::new(r.x, y, r.w, TOUCH), room, &label, Cr::Mix(Mx::Ask(Ask::Output)));
            y += TOUCH + S2;
            for (k, x) in st.sends.iter().enumerate() {
                let b = Rect::new(r.x, y, r.w, TOUCH);
                y += TOUCH + S1;
                if cut(b, room).is_none() {
                    continue;
                }
                let level = Rect::new(b.x, b.y, b.w - 2.0 * (TOUCH + S1), TOUCH);
                p.outlined(level.x, level.y, level.w, level.h, kit::R2, kit::INK0, 1.0, kit::LINE_SOFT);
                p.rect(
                    level.x + 1.0,
                    level.y + 1.0,
                    (level.w - 2.0) * x.level,
                    level.h - 2.0,
                    kit::R2,
                    fade(SENDS, 0x50),
                );
                let name = strips.get(x.to).map_or("", |t| t.name.as_str());
                p.text_in(level.x + S2, level.y + 29.0, level.w - 60.0, NAME, name);
                let db = db_text(x.level);
                p.text(level.x + level.w - S2 - p.text_width(VALUE, &db), level.y + 28.0, VALUE, &db);
                touch(s, level, room, Cr::Turn(strip_id(i, STRIP_SEND + k as u8)));
                let pre = Rect::new(level.x + level.w + S1, b.y, TOUCH, TOUCH);
                toggle_in(p, s, pre, room, "Pre", x.pre, SENDS, Cr::Mix(Mx::Pre(k as u8)));
                let off = Rect::new(pre.x + TOUCH + S1, b.y, TOUCH, TOUCH);
                if cut(off, room).is_some_and(|c| c.h >= off.h * 0.5) {
                    let t = Target::Create(Cr::Mix(Mx::Unsend(k as u8)));
                    kit::icon_button(p, s, off, kit::Icon::Close, kit::Look::Quiet, t);
                }
            }
            self.wide_button(p, s, Rect::new(r.x, y, r.w, TOUCH), room, "Add send", Cr::Mix(Mx::Ask(Ask::Send)));
            y += TOUCH + S2;
        }
        y = self.sidechains(p, s, Rect::new(r.x, y, r.w, 0.0), room, i);
        // What comes in: channels, then strips by their output or a send.
        let strips = &self.project.strips;
        let mut from: Vec<&str> =
            self.project.channels.iter().filter(|c| c.strip == i).map(|c| c.name.as_str()).collect();
        let feeds = |t: &Strip| t.output == i || t.sends.iter().any(|x| x.to == i);
        from.extend(
            strips.iter().enumerate().skip(1).filter(|&(k, t)| k != i && feeds(t)).map(|(_, t)| t.name.as_str()),
        );
        let mut line = |text: &str, st: Style| {
            y += 16.0;
            if y > room.y && y < room.y + room.h {
                p.text_in(r.x + S1, y, r.w - S2, st, text);
            }
        };
        line("Plays into it", kit::CAPTION);
        if from.is_empty() {
            line("Nothing yet", SMALL);
        }
        for pair in from.chunks(3) {
            line(&pair.join(",  "), SMALL);
        }
        y + S2
    }

    /// Strips to pick from for the chosen one's output or a new send.
    fn pick_strip(&mut self, p: &mut Painter, s: &mut State, r: Rect, room: Rect, i: usize, what: Ask) -> f32 {
        let mut y = r.y;
        for (k, st) in self.project.strips.iter().enumerate() {
            let open = match what {
                Ask::Output => self.project.strips[i].output == k || self.project.can_route(i, k),
                Ask::Duck => self.project.can_route(i, k),
                Ask::Mixes => false,
                Ask::Send => self.project.can_route(i, k) && !self.project.strips[i].sends.iter().any(|x| x.to == k),
                Ask::Effect(_) => self.project.filled(k).count() < SLOTS,
            };
            if k == i || !open {
                continue;
            }
            let b = Rect::new(r.x, y, r.w, TOUCH);
            self.wide_button(p, s, b, room, &st.name, Cr::Mix(Mx::To(k)));
            if cut(b, room).is_some() {
                p.rect(b.x + S2, b.y + S3, 4.0, b.h - S3 * 2.0, 2.0, tint_of(k, st));
            }
            y += TOUCH + S1;
        }
        if what == Ask::Output {
            self.wide_button(
                p,
                s,
                Rect::new(r.x, y, r.w, TOUCH),
                room,
                "Nowhere (sends only)",
                Cr::Mix(Mx::To(NOWHERE)),
            );
            y += TOUCH + S1;
        }
        self.wide_button(p, s, Rect::new(r.x, y, r.w, TOUCH), room, "Cancel", Cr::Mix(Mx::Ask(what)));
        y + TOUCH + S1
    }

    /// The chosen strip's own knobs, switches, colour and tools.
    fn strip_page(&mut self, p: &mut Painter, s: &mut State, r: Rect, room: Rect, i: usize) -> f32 {
        let st = &self.project.strips[i];
        let tint = tint_of(i, st);
        let third = (r.w - S2) / 3.0;
        let mut y = r.y;
        let dials = [
            ("Trim", format!("{:+.1} dB", st.trim), (st.trim + 24.0) / 48.0, STRIP_TRIM),
            ("Pan", pan_text(st.pan), (st.pan + 1.0) * 0.5, STRIP_PAN),
            ("Width", format!("{:.0}%", st.width * 100.0), st.width * 0.5, STRIP_WIDTH),
        ];
        for (n, (name, text, at, index)) in dials.iter().enumerate() {
            let b = Rect::new(r.x + n as f32 * (third + S1), y, third, 84.0);
            let shown = Dial { name, text, at: *at, tint, centred: true };
            dial(p, s, b, room, &shown, strip_id(i, *index));
        }
        y += 88.0;
        for (n, (label, on, m)) in
            [("Polarity", st.flip, Mx::Flip), ("Swap L/R", st.swap, Mx::Swap), ("FX off", st.fx_off, Mx::FxOff)]
                .into_iter()
                .enumerate()
        {
            let b = Rect::new(r.x + n as f32 * (third + S1), y, third, TOUCH);
            toggle_in(p, s, b, room, label, on, HOT, Cr::Mix(m));
        }
        y += TOUCH + S2;
        if i > 0 {
            let b = Rect::new(r.x, y, r.w, TOUCH);
            let label = if self.arming(i) { "Armed to record" } else { "Arm to record" };
            toggle_in(p, s, b, room, label, self.arming(i), kit::REC, Cr::Mix(Mx::Arm(i)));
            y += TOUCH + S2;
        }
        y = self.timing(p, s, Rect::new(r.x, y, r.w, 0.0), room, i, tint);
        let quarter = (r.w - S1 * 3.0) / 4.0;
        for (n, &ink) in COLOURS[1..].iter().enumerate() {
            let c = n + 1;
            let b = Rect::new(r.x + (n % 4) as f32 * (quarter + S1), y + (n / 4) as f32 * TOUCH, quarter, TOUCH);
            if cut(b, room).is_none() {
                continue;
            }
            let on = usize::from(st.colour) == c;
            p.outlined(b.x, b.y + S2, b.w, b.h - S4, kit::R2, rgb(ink), if on { 2.0 } else { 0.0 }, look::HEAD);
            touch(s, b, room, Cr::Mix(Mx::Colour(if on { 0 } else { c as u8 })));
        }
        y += 2.0 * TOUCH + S2;
        let tools = [
            ("Rename", Cr::Rename(Named::Strip(i)), true),
            ("Clone", Cr::Mix(Mx::Do(Tool::Clone)), true),
            ("Ungroup", Cr::Mix(Mx::Group(groups::Gp::Part)), st.group != Group::No),
            ("Remove", Cr::Mix(Mx::Do(Tool::Remove)), i > 0),
            ("Move", Cr::Mix(Mx::Do(Tool::Left)), i > 1),
            ("Move", Cr::Mix(Mx::Do(Tool::Right)), i > 0 && i + 1 < self.project.strips.len()),
            ("Copy FX", Cr::Mix(Mx::Do(Tool::Copy)), true),
            ("Paste FX", Cr::Mix(Mx::Do(Tool::Paste)), self.desk.copied.is_some()),
            ("To audio", Cr::Mix(Mx::Do(Tool::Bounce)), i > 0),
            ("Keep chain", Cr::Fx(Fx::KeepChain), self.project.filled(i).next().is_some()),
            ("Chains", Cr::Fx(Fx::Chains), true),
        ];
        // Only what can be done now is offered.
        let tools: Vec<_> = tools.into_iter().filter(|t| t.2).collect();
        for (n, &(label, t, _)) in tools.iter().enumerate() {
            let b = Rect::new(r.x + (n % 3) as f32 * (third + S1), y + (n / 3) as f32 * (TOUCH + S1), third, TOUCH);
            self.wide_button(p, s, b, room, label, t);
        }
        y + tools.len().div_ceil(3) as f32 * (TOUCH + S1)
    }

    /// The master's loudness as it plays (or as last measured), the chosen strip's sound drawn, and the tools that
    /// finish a song.
    fn loudness_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let target = TARGETS[self.desk.target];
        let live = self.live.as_ref().filter(|l| l.playing()).map(Live::loudness);
        let rep = self.desk.report.as_ref();
        let of = |l: fn(&loudness::Live) -> f32, m: fn(&Report) -> f32| {
            live.as_ref().map(l).or(rep.map(m)).filter(|v| v.is_finite())
        };
        let whole = of(|l| l.integrated, |r| r.integrated);
        let near = |v: f32| match (v - target).abs() {
            d if d <= 1.0 => SAFE,
            d if d <= 3.0 => HOT,
            _ => TEXT,
        };
        let ink = whole.map_or(DIM, near);
        let one = |v: Option<f32>| v.map_or("--".to_owned(), |v| format!("{v:.1}"));
        p.text(r.x, r.y + 12.0, TITLE, if live.is_some() { "Master, live" } else { "Master" });
        let w = p.text(r.x, r.y + 42.0, Style { colour: ink, ..BIG }, &one(whole));
        p.text(r.x + w + S1, r.y + 42.0, Style { colour: DIM, ..VALUE }, "LUFS");
        let peak = of(|l| l.true_peak, |r| r.true_peak);
        let peak_ink = if peak.is_some_and(|t| t > CEILING) { OVER } else { TEXT };
        let cells = [
            ("Moment", of(|l| l.momentary, |r| r.momentary_max), TEXT),
            ("Short", of(|l| l.short, |r| r.short_max), TEXT),
            ("Range", of(|l| l.range, |r| r.range), TEXT),
            ("Peak", peak, peak_ink),
        ];
        let cx = r.x + r.w * 0.4;
        let cw = (r.x + r.w - cx) / 4.0;
        for (n, (name, v, ink)) in cells.into_iter().enumerate() {
            p.text(cx + n as f32 * cw, r.y + 25.0, TINY, name);
            p.text(cx + n as f32 * cw, r.y + 40.0, Style { colour: ink, ..VALUE }, &one(v));
        }
        // Loudness on a -36..0 scale with the target marked, this moment's lighter over the whole's.
        let bar = Rect::new(r.x, r.y + 52.0, r.w, 8.0);
        let at = |l: f32| bar.w * ((l + 36.0) / 36.0).clamp(0.0, 1.0);
        p.rect(bar.x, bar.y, bar.w, bar.h, 4.0, kit::INK0);
        if let Some(m) = live.as_ref().map(|l| l.momentary).filter(|m| m.is_finite()) {
            p.rect(bar.x, bar.y, at(m), bar.h, 4.0, fade(near(m), 0x60));
        }
        if let Some(v) = whole {
            p.rect(bar.x, bar.y + 2.0, at(v), bar.h - 4.0, 2.0, ink);
        }
        p.rect(bar.x + at(target) - 1.0, bar.y - 3.0, 2.0, bar.h + 6.0, 1.0, TEXT);
        // Correlation from -1 to 1: the sides against each other, in the middle, alike.
        let cb = Rect::new(r.x, bar.y + 16.0, r.w, 6.0);
        p.rect(cb.x, cb.y, cb.w, cb.h, 3.0, kit::INK0);
        p.rect(cb.x + cb.w * 0.5, cb.y - 2.0, 1.0, cb.h + 4.0, 0.0, kit::LINE);
        if let Some(c) = of(|l| l.correlation, |r| r.correlation) {
            let x = (cb.x + cb.w * (c + 1.0) * 0.5 - 3.0).clamp(cb.x, cb.x + cb.w - 6.0);
            p.rect(x, cb.y - 2.0, 6.0, cb.h + 4.0, 3.0, correlation_ink(c));
        }
        for (t, x) in [("Out of phase", 0.0), ("Wide", 0.5), ("Mono", 1.0)] {
            p.text(cb.x + (cb.w - p.text_width(TINY, t)) * x, cb.y + 17.0, TINY, t);
        }
        let y = cb.y + 24.0;
        let buttons = TOUCH * 2.0 + S1;
        let by = (r.y + r.h - buttons).max(y);
        let sp = Rect::new(r.x, y, r.w, by - S2 - y);
        if sp.h >= 24.0 {
            self.sound_view(p, s, sp, live.is_some());
        }
        let third = (r.w - S2) / 3.0;
        let task = self.desk.job.as_ref().map(|j| j.0);
        let b = |c: usize, row: usize, n: f32| {
            Rect::new(r.x + c as f32 * (third + S1), by + row as f32 * (TOUCH + S1), third * n + S1 * (n - 1.0), TOUCH)
        };
        let label = if task == Some(Task::Measure) { "Measuring" } else { "Analyze" };
        chip(p, s, b(0, 0, 1.0), label, false, Cr::Mix(Mx::Loud(0)));
        chip(p, s, b(1, 0, 1.0), &format!("Aim {target:.0}"), false, Cr::Mix(Mx::Loud(2)));
        chip(p, s, b(2, 0, 1.0), "Even EQ", false, Cr::Mix(Mx::Loud(3)));
        let label = match (&self.desk.reference, task) {
            (_, Some(Task::Reference)) => "Listening",
            (Some((name, _)), _) => name.as_str(),
            _ => "Reference",
        };
        chip(p, s, b(0, 1, 1.0), label, self.desk.reference.is_some(), Cr::Mix(Mx::Loud(4)));
        let label = if task == Some(Task::Master) { "Mastering" } else { "Auto master" };
        let auto = Target::Create(Cr::Mix(Mx::Loud(1)));
        kit::tool(p, s, b(1, 1, 2.0), (Some(kit::Icon::Wand), label), kit::Look::Main(SUGAR), auto);
    }

    /// The chosen strip's sound as it plays: its spectrum, its wave or its stereo field, a tap for the next; when
    /// stopped, the spectrum last measured, with the reference's over it.
    fn sound_view(&mut self, p: &mut Painter, s: &mut State, r: Rect, live: bool) {
        p.rect(r.x, r.y, r.w, r.h, kit::R2, kit::INK0);
        hit(s, kit::touch(r), Target::Create(Cr::Mix(Mx::Loud(5))));
        let i = self.chosen();
        let tint = tint_of(i, &self.project.strips[i]);
        let g = Rect::new(r.x + S1, r.y + S1, r.w - S2, r.h - S2);
        if live {
            self.listen(i);
            match self.desk.view {
                0 => self.ear.draw(p, g, fade(tint, 0xc0)),
                1 => self.ear.wave(p, g, tint),
                _ => self.ear.field(p, g, tint),
            }
            let what = ["Spectrum", "Wave", "Field"][usize::from(self.desk.view)];
            p.text(g.x + 2.0, g.y + 9.0, TINY, &format!("{what}  {}", self.project.strips[i].name));
            return;
        }
        let Some(rep) = &self.desk.report else {
            let hint = if self.desk.job.is_some() { "Listening..." } else { "Play, or Analyze to see the spectrum" };
            return kit::centred(p, r, Style { colour: kit::TEXT3, ..SMALL }, hint);
        };
        let w = g.w / BANDS.len() as f32;
        let up = |db: f32| ((db + 60.0) / 60.0).clamp(0.0, 1.0) * g.h;
        for (n, &db) in rep.spectrum.iter().enumerate() {
            let x = g.x + n as f32 * w;
            p.rect(x + 1.0, g.y + g.h - up(db), (w - 2.0).max(1.0), up(db), 1.5, look::mix(kit::INK0, kit::NOTE, 0.75));
            if let Some((_, of)) = &self.desk.reference {
                p.rect(x, g.y + g.h - up(of.spectrum[n]) - 1.0, w, 2.0, 1.0, TEXT);
            }
        }
    }
}

/// A switch in a pane that scrolls: drawn and touched while all of it shows.
#[allow(clippy::too_many_arguments, reason = "a switch's look is all of these")]
pub(super) fn toggle_in(p: &mut Painter, s: &mut State, r: Rect, room: Rect, label: &str, on: bool, tint: u32, t: Cr) {
    if cut(r, room).is_some_and(|c| c.h >= r.h * 0.5) {
        toggle(p, s, r, label, on, tint, t);
    }
}

/// One of a row of choices in a pane that scrolls: washed in `tint` when it is the one on.
#[allow(clippy::too_many_arguments, reason = "a choice's look is all of these")]
fn choice_in(p: &mut Painter, s: &mut State, r: Rect, room: Rect, label: &str, on: bool, tint: u32, t: Cr) {
    if cut(r, room).is_some_and(|c| c.h >= r.h * 0.5) {
        let look = if on { kit::Look::On(tint) } else { kit::Look::Plain };
        kit::small(p, s, r, label, look, Target::Create(t));
    }
}

/// The song or a pattern of `project` rendered and measured.
fn measured(project: &Project, what: What) -> Report {
    let (l, r) = split(&render::render(project, what, render::RATE));
    loudness::measure(&l, &r, render::RATE as f32)
}

/// An effect of the studio's as a slot of the document.
fn insert_of(spec: &EffectSpec) -> Insert {
    let kind = EffectKind::ALL.iter().position(|k| *k == spec.kind).map_or(0, |k| k as u8 + 1);
    let mut ins = Insert::new(kind);
    for (n, (knob, d)) in ins.knobs.iter_mut().zip(spec.descs()).enumerate() {
        *knob = d.to_unit(spec.value(n));
    }
    ins.mix = spec.mix;
    ins
}

/// Interleaved stereo as its two channels.
fn split(frames: &[f32]) -> (Vec<f32>, Vec<f32>) {
    frames.as_chunks::<2>().0.iter().map(|&[l, r]| (l, r)).unzip()
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::fxui::fx_name;
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::View;
    use djsugar_studio::fx::EQ_PARAMS;
    use djsugar_studio::instrument::{InstrumentSpec, Kind};

    /// The kind of the effect called `name`.
    fn of(name: &str) -> u8 {
        EffectKind::ALL.iter().position(|k| k.name() == name).map_or(0, |k| k as u8 + 1)
    }

    #[test]
    fn a_peak_line_is_held_for_its_time_then_falls_and_the_loudest_stays() {
        let mut m = Meter::default();
        let loud = Level { peak: [0.5, 0.25], rms: [0.1; 2] };
        m.take(loud, 0.01, 1.0);
        for _ in 0..9 {
            m.take(Level::default(), 0.1, 1.0);
        }
        assert_eq!((m.held, m.peak[0] < 0.01), ([0.5, 0.25], true), "the bar falls, the line stands");
        for _ in 0..10 {
            m.take(Level::default(), 0.1, 1.0);
        }
        assert!(m.held[0] < 0.2, "then it falls too: {:?}", m.held);
        assert_eq!((m.most, m.over), (0.5, false));
        // The same time in finer steps comes to the same place, whatever the screen's rate.
        let fall = |n: usize| {
            let mut m = Meter::default();
            m.take(loud, 0.0, 0.0);
            (0..n).for_each(|_| m.take(Level::default(), 0.5 / n as f32, 0.0));
            m.peak[0]
        };
        assert!((fall(5) / fall(60) - 1.0).abs() < 1e-3);
        m.take(loud, 0.01, f32::INFINITY);
        m.take(Level::default(), 1e4, f32::INFINITY);
        assert_eq!(m.held[0], 0.5, "held for good");
        m.clear();
        assert_eq!((m.most, m.held), (0.0, [0.0; 2]));
    }

    #[test]
    fn the_fader_taper_runs_on_decibels_and_back() {
        assert_eq!(taper(1.0), 1.0);
        assert_eq!(taper(0.0), 0.0);
        assert!((taper(0.5) - (1.0 - 6.02 / 60.0)).abs() < 1e-3, "half the gain is 6 dB down");
        for u in [0.1, 0.5, 0.9] {
            assert!((taper(gain(u)) - u).abs() < 1e-5);
        }
    }

    #[test]
    fn eq_bands_drag_by_touch_and_every_mixer_control_is_touch_sized_on_a_phone() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::MIXER;
        paint_at(&mut s, 890.0, 411.0);
        let small = s
            .hits
            .iter()
            .filter(|h| {
                matches!(
                    h.target,
                    Target::Create(
                        Cr::Fader(_) | Cr::Turn(_) | Cr::StripMute(_) | Cr::Mix(Mx::Pick(_) | Mx::Tab(_) | Mx::Slot(_))
                    )
                )
            })
            .find(|h| h.rect.w < TOUCH - 0.5 || h.rect.h < TOUCH - 0.5);
        assert!(small.is_none(), "every strip control is at least a touch: {small:?}");
        s.create.desk.tab = 4;
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.rect_of(Target::Create(Cr::Mix(Mx::Loud(1)))).is_some(), "auto-master is beside the strips");
        s.create.project.strips[0].inserts[0] = Insert::new(of("EQ"));
        s.create.insert = Some((0, 0));
        paint_at(&mut s, 890.0, 411.0);
        let r = s.rect_of(Target::Create(Cr::Fx(Fx::Node(2)))).expect("the first bell is on the curve");
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(Cr::Fx(Fx::Node(2)), (x, y));
        s.create_drag(Cr::Fx(Fx::Node(2)), x + 40.0, y - 50.0);
        s.create_release(Cr::Fx(Fx::Node(2)), (x + 40.0, y - 50.0));
        let k = s.create.project.strips[0].inserts[0].knobs;
        assert!(EQ_PARAMS[4].from_unit(k[4]) > 3.0, "dragged up, the bell boosts");
        assert!(EQ_PARAMS[3].from_unit(k[3]) > 500.0, "dragged right, it rises in frequency");
    }

    /// A tap in the middle of what `t` is drawn as.
    pub(super) fn tap(s: &mut State, t: Cr) {
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, at);
        s.create_release(t, at);
        paint_at(s, 890.0, 411.0);
    }

    fn pull(s: &mut State, t: Cr, (dx, dy): (f32, f32)) {
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, (x, y));
        s.create_drag(t, x + dx, y + dy);
        s.create_release(t, (x + dx, y + dy));
        paint_at(s, 890.0, 411.0);
    }

    fn filled(s: &State, i: usize) -> Vec<&'static str> {
        s.create.project.strips[i].inserts.iter().filter(|x| x.kind > 0).map(|x| fx_name(x.kind)).collect()
    }

    #[test]
    fn effects_are_picked_switched_carried_and_taken_off_by_touch() {
        let mut s = mix();
        paint_at(&mut s, 890.0, 411.0);
        assert_eq!(filled(&s, 1), ["EQ 7", "Comp", "Drive"]);
        // One carried down by a row changes places with the next.
        pull(&mut s, Cr::Mix(Mx::Slot(0)), (0.0, TOUCH + S1));
        assert_eq!(filled(&s, 1), ["Comp", "EQ 7", "Drive"]);
        tap(&mut s, Cr::Mix(Mx::SlotOn(0)));
        assert!(s.create.project.strips[1].inserts[0].off);
        // A new one goes into the first empty slot and opens; taken off, its panel shuts.
        tap(&mut s, Cr::Mix(Mx::Fill));
        // Its shelf is further down than a phone shows at once.
        let reverb = Cr::Fx(Fx::Kind(of("Reverb")));
        for _ in 0..40 {
            if s.rect_of(Target::Create(reverb)).is_none() {
                s.create_wheel(450.0, 300.0, -TOUCH);
                paint_at(&mut s, 890.0, 411.0);
            }
        }
        tap(&mut s, reverb);
        assert_eq!((filled(&s, 1), s.create.insert), (vec!["Comp", "EQ 7", "Drive", "Reverb"], Some((1, 3))));
        tap(&mut s, Cr::Fx(Fx::Pick));
        tap(&mut s, Cr::Fx(Fx::Kind(0)));
        assert_eq!((filled(&s, 1).len(), s.create.insert), (3, None));
        // Shut without picking, the empty slot stays empty.
        tap(&mut s, Cr::Mix(Mx::Fill));
        tap(&mut s, Cr::Fx(Fx::Shut));
        assert_eq!((filled(&s, 1).len(), s.create.insert), (3, None));
    }

    #[test]
    fn strips_are_routed_from_their_arrows_their_page_and_the_grid_and_never_in_a_loop() {
        let mut s = mix();
        s.create.desk.strip = 2;
        paint_at(&mut s, 1920.0, 1080.0);
        let sends = |s: &State, i: usize| s.create.project.strips[i].sends.iter().map(|x| x.to).collect::<Vec<_>>();
        let r = s.rect_of(Target::Create(Cr::Mix(Mx::Feed(3)))).expect("the way to the strip beside");
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(Cr::Mix(Mx::Feed(3)), at);
        s.create_release(Cr::Mix(Mx::Feed(3)), at);
        assert_eq!(sends(&s, 2), [3]);
        s.create.desk.strip = 3;
        paint_at(&mut s, 1920.0, 1080.0);
        assert!(s.rect_of(Target::Create(Cr::Mix(Mx::Feed(2)))).is_none(), "no way back: it would loop");
        // On its page: a send picked from the list, tapped before the fader, then taken away.
        (s.create.desk.strip, s.create.desk.tab) = (2, 1);
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Mix(Mx::Ask(Ask::Send)));
        tap(&mut s, Cr::Mix(Mx::To(4)));
        assert_eq!(sends(&s, 2), [3, 4]);
        tap(&mut s, Cr::Mix(Mx::Pre(1)));
        assert!(s.create.project.strips[2].sends[1].pre);
        tap(&mut s, Cr::Mix(Mx::Unsend(0)));
        assert_eq!(sends(&s, 2), [4]);
        tap(&mut s, Cr::Mix(Mx::Ask(Ask::Output)));
        tap(&mut s, Cr::Mix(Mx::To(1)));
        assert_eq!(s.create.project.strips[2].output, 1);
        // On the grid: a channel moved, and a crossing stepped from nothing to a send to the output.
        tap(&mut s, Cr::Mix(Mx::Routes));
        tap(&mut s, Cr::Mix(Mx::Cross(0, 2)));
        assert_eq!(s.create.project.channels[0].strip, 2);
        s.create.desk.at[1].1 = f32::MAX;
        paint_at(&mut s, 890.0, 411.0);
        let row = s.create.project.channels.len() + 5 - 1;
        tap(&mut s, Cr::Mix(Mx::Cross(row, 3)));
        assert_eq!(sends(&s, 5), [3]);
        tap(&mut s, Cr::Mix(Mx::Cross(row, 3)));
        assert_eq!((sends(&s, 5), s.create.project.strips[5].output), (vec![], 3));
        tap(&mut s, Cr::Mix(Mx::Cross(row, 3)));
        assert_eq!(s.create.project.strips[5].output, NOWHERE);
    }

    #[test]
    fn linked_faders_move_together_and_compare_swaps_the_two_mixes() {
        let mut s = mix();
        paint_at(&mut s, 890.0, 411.0);
        s.create.project.strips[2].volume = 0.4;
        tap(&mut s, Cr::Mix(Mx::Compare));
        tap(&mut s, Cr::Mix(Mx::Link));
        tap(&mut s, Cr::Mix(Mx::Pick(2)));
        pull(&mut s, Cr::Fader(1), (0.0, 60.0));
        let v = |s: &State, i: usize| s.create.project.strips[i].volume;
        let (a, b) = (v(&s, 1), v(&s, 2));
        assert!((a / 0.8 - b / 0.4).abs() < 1e-3 && a < 0.5, "as many decibels each: {a} {b}");
        assert_eq!(v(&s, 3), 0.8, "one not linked stays");
        tap(&mut s, Cr::Mix(Mx::Compare));
        assert_eq!((v(&s, 1), v(&s, 2)), (0.8, 0.4));
        tap(&mut s, Cr::Mix(Mx::Compare));
        assert_eq!((v(&s, 1), v(&s, 2)), (a, b));
    }

    #[test]
    fn a_strip_is_copied_moved_and_removed_with_its_routes_kept() {
        let mut s = mix();
        let (none, alt) = (Mods::default(), Mods { alt: true, ..Mods::default() });
        s.create.desk.tab = 2;
        paint_at(&mut s, 890.0, 411.0);
        s.create_key(Key::Right, alt);
        let names = |s: &State| s.create.project.strips.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
        assert_eq!((names(&s)[1].as_str(), names(&s)[2].as_str(), s.create.desk.strip), ("Bass", "Drums", 2));
        assert_eq!(s.create.project.channels[0].strip, 2, "the kick follows its strip");
        let n = names(&s).len();
        s.create_key(Key::Char('d'), Mods { ctrl: true, ..none });
        assert_eq!((names(&s).len(), names(&s)[3].as_str()), (n + 1, "Drums copy"));
        s.create_key(Key::Delete, none);
        assert_eq!(names(&s).len(), n);
        s.create.desk.strip = 0;
        s.create_key(Key::Delete, none);
        assert_eq!(names(&s).len(), n, "the master stays");
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..none });
        assert_eq!(names(&s).len(), n + 1, "undone in one step");
    }

    #[test]
    fn auto_master_brings_the_song_to_the_target_under_the_ceiling() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.desk.target = 0;
        s.with_create(|c, s| c.loud_press(s, 1));
        for _ in 0..600 {
            s.with_create(|c, s| c.desk_tick(s));
            if !s.create.desk.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let rep = s.create.desk.report.clone().expect("measured");
        assert!((rep.integrated - TARGETS[0]).abs() < 1.5, "{rep:?}");
        assert!(rep.true_peak <= CEILING + 0.6, "{rep:?}");
        let last = s.create.project.strips[0].inserts.iter().rfind(|x| x.kind > 0).map(|x| fx_name(x.kind));
        assert_eq!(last, Some("Limit"), "the limiter comes last");
    }

    /// A busy little mix: sends, a return, colours, a chain on the drums.
    pub(super) fn mix() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::MIXER;
        let p = &mut s.create.project;
        for name in ["Vocals", "Keys", "Room", "Echo", "Drum bus"] {
            p.add_strip(name);
        }
        p.strips[1].inserts[0] = Insert::new(of("EQ 7"));
        p.strips[1].inserts[1] = Insert::new(of("Comp"));
        p.strips[1].inserts[2] = Insert { off: true, mix: 0.4, ..Insert::new(of("Drive")) };
        p.strips[1].output = 8;
        p.strips[1].sends = vec![SendTo { to: 6, level: 0.4, pre: false }, SendTo { to: 7, level: 0.2, pre: true }];
        p.strips[4].inserts[0] = Insert::new(of("Reverb"));
        p.strips[4].sends = vec![SendTo { to: 6, level: 0.7, pre: false }];
        (p.strips[2].mute, p.strips[4].solo, p.strips[5].colour) = (true, true, 7);
        let n = p.strips.len();
        s.create.desk.strip = 1;
        s.create.desk.meters = (0..n)
            .map(|i| {
                let a = 1.0 / (i + 1) as f32;
                Meter {
                    peak: [0.7 * a, 0.6 * a],
                    held: [0.9 * a, 0.8 * a],
                    rms: [0.3 * a, 0.25 * a],
                    over: i == 1,
                    most: 1.1 * a,
                    ..Meter::default()
                }
            })
            .collect();
        s
    }

    /// Every page of the mixer and every effect's panel as pictures, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn mixer_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let frames = render::render(&crate::create::template(1), What::Pattern(0), render::RATE);
        let (l, r) = split(&frames);
        let report = loudness::measure(&l, &r, render::RATE as f32);
        type Set<'a> = Box<dyn Fn(&mut State) + 'a>;
        let mut all: Vec<(String, Set)> = vec![
            ("strips".into(), Box::new(|_| {})),
            ("routes".into(), Box::new(|s| s.create.desk.tab = 1)),
            ("ask".into(), Box::new(|s| (s.create.desk.tab, s.create.desk.ask) = (1, Some(Ask::Send)))),
            ("strip".into(), Box::new(|s| s.create.desk.tab = 2)),
            (
                "follow".into(),
                Box::new(|s| {
                    let gain = ParamId::new(1, Slot::Strip, djsugar_studio::param::STRIP_GAIN);
                    s.with_create(|c, s| c.follow_new(s, gain));
                    s.with_create(|c, s| c.follow_press(s, 1, Fo::From(0)));
                }),
            ),
            ("follow_none".into(), Box::new(|s| s.create.desk.tab = 3)),
            (
                "level".into(),
                Box::new(|s| {
                    (s.create.desk.tab, s.create.desk.strip) = (4, 0);
                    s.create.desk.report = Some(report.clone());
                }),
            ),
            (
                "mixes".into(),
                Box::new(|s| {
                    for name in ["Verse", "Louder drums"] {
                        s.create.project.keep_mix(name);
                    }
                    (s.create.desk.ask, s.create.desk.open) = (Some(Ask::Mixes), true);
                }),
            ),
            (
                "rooms".into(),
                Box::new(|s| {
                    s.create.project.strips[1].inserts[3] = Insert::new(of("Space"));
                    let n = s.create.project.add_impulse("/r/Old church.wav".into());
                    s.create.project.strips[1].inserts[3].impulse = Some(n);
                    s.create.picked = Some(("Stairwell clap".into(), "/r/s.wav".into()));
                    s.create.insert = Some((1, 3));
                    s.with_create(|c, s| c.fx_press(s, Fx::Rooms));
                }),
            ),
            ("grid".into(), Box::new(|s| s.create.desk.routes = true)),
            ("map".into(), Box::new(|s| (s.create.desk.routes, s.create.desk.map) = (true, true))),
            (
                "group".into(),
                Box::new(|s| {
                    s.with_create(|c, s| c.duck_under(s, 1, 2));
                    s.with_create(|c, s| c.arm(s, 1));
                    s.create.project.group_strips(&[2, 5], "Music");
                    let g = s.create.project.group_strips(&[6, 7], "Rooms").unwrap();
                    s.create.project.strips[g].group = Group::Folded;
                    s.create.desk.tab = 1;
                }),
            ),
            (
                "auto".into(),
                Box::new(|s| {
                    let p = &mut s.create.project;
                    *p = crate::create::Project::default();
                    let saw = crate::create::Sound::Synth { wave: 1, attack: 5, release: 120, glide: 0 };
                    for (name, keys) in [("Lead", &[72u8][..]), ("Chords", &[67, 70, 72]), ("Stabs", &[60, 72])] {
                        let c = p.add_channel(name, saw.clone());
                        p.patterns[0].notes[c] =
                            keys.iter().map(|&k| crate::create::Note::new(0, 384, k, 100)).collect();
                    }
                    p.patterns[0].notes[4].push(crate::create::Note::new(0, 384, 33, 110));
                    s.with_create(|c, s| c.mix_press(s, Mx::Auto(Am::Go)));
                    while s.create.desk.busy() {
                        paint_at(s, 890.0, 411.0);
                    }
                }),
            ),
            (
                "picker".into(),
                Box::new(|s| {
                    s.create.insert = Some((1, 3));
                    s.with_create(|c, s| c.fx_press(s, Fx::Pick));
                }),
            ),
            (
                "menu".into(),
                Box::new(|s| {
                    s.create.insert = Some((1, 1));
                    paint_at(s, 890.0, 411.0);
                    let id = ParamId::new(1, Slot::Insert(1), 1);
                    s.with_create(|c, s| c.knob_menu(s, Cr::Turn(id), id));
                }),
            ),
        ];
        for (name, k) in [("desk_full", None), ("desk_slot", Some(false)), ("desk_carry", Some(true))] {
            let set = move |s: &mut State| {
                s.create.project.fill_strips();
                for (i, n) in [(1, 10), (2, 6), (3, 3), (11, 4), (60, 7), (124, 2)] {
                    for (k, x) in s.create.project.strips[i].inserts.iter_mut().take(n).enumerate() {
                        let kind = ((i + k * 7) % EffectKind::ALL.len()) as u8 + 1;
                        *x = Insert { off: k % 4 == 3, mix: 1.0 - k as f32 * 0.08, ..Insert::new(kind) };
                    }
                }
                let Some(moved) = k else { return };
                let at = |s: &State, m| {
                    let r = s.rect_of(Target::Create(Cr::Mix(m))).expect("on the screen");
                    (r.x + r.w * 0.5, r.y + r.h * 0.5)
                };
                let (w, h) = super::super::tests::SIZE.get();
                paint_at(s, w, h);
                let (a, b) = (at(s, Mx::Slot(1)), at(s, Mx::Pick(2)));
                s.pointer_down(1, a.0, a.1);
                crate::clock::pass(std::time::Duration::from_millis(crate::state::LONG_PRESS_MS as u64));
                s.tick();
                if moved {
                    s.pointer_move(1, b.0, b.1);
                } else {
                    s.pointer_up(1, a.1);
                }
            };
            all.push((name.into(), Box::new(set)));
        }
        for (name, kind) in [("deep", Kind::Deep { table: None }), ("trio", Kind::Trio), ("synth", Kind::Synth)] {
            let set = move |s: &mut State| {
                s.create.section = super::super::SOUND;
                let c = s.create.channel;
                s.create.project.set_sound(c, crate::create::Sound::Studio(InstrumentSpec::new(kind.clone())));
                s.with_create(|c, s| c.fx_press(s, Fx::Knobs));
                paint_at(s, 890.0, 411.0);
                std::thread::sleep(std::time::Duration::from_millis(1500));
            };
            all.push((format!("inst_{name}"), Box::new(set)));
        }
        for (n, k) in EffectKind::ALL.iter().enumerate() {
            let set = move |s: &mut State| {
                s.create.project.strips[1].inserts[0] = Insert::new(n as u8 + 1);
                s.create.insert = Some((1, 0));
                if *k == EffectKind::ParamEq {
                    let knobs = &mut s.create.project.strips[1].inserts[0].knobs;
                    (knobs[6], knobs[14], knobs[18]) = (0.65, 0.38, 0.6);
                }
                // The picture is asked for, then waited for.
                paint_at(s, 890.0, 411.0);
                std::thread::sleep(std::time::Duration::from_millis(400));
            };
            all.push((format!("fx_{}", k.name().replace(' ', "_")), Box::new(set)));
        }
        let only = std::env::var("CREATE_ONLY").unwrap_or_default();
        for (size, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            for (name, set) in all.iter().filter(|x| x.0.contains(&only)) {
                let mut s = mix();
                paint_at(&mut s, w as f32 / scale, h as f32 / scale);
                set(&mut s);
                let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w as f32 / scale, h as f32 / scale);
                let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
                gpu.render(&mut p, 0);
                gpu.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for c in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[c[2], c[1], c[0]]);
                        }
                    }
                    std::fs::write(format!("{dir}/{name}_{size}.ppm"), out).unwrap();
                });
            }
        }
    }

    #[test]
    fn a_strip_becomes_an_audio_clip_that_sounds_as_it_did() {
        let dir = std::env::temp_dir().join(format!("djsugar-strip-bounce-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::MIXER;
        s.create.project = crate::create::template(1);
        s.create.desk.strip = 1;
        s.create.project.strips[1].volume = 0.5;
        s.create.project.strips[1].sends = vec![SendTo { to: 3, level: 0.5, pre: false }];
        let energy = |s: &State| {
            let sound = render::render(&s.create.project, What::Song, render::RATE);
            sound.iter().map(|v| v * v).sum::<f32>().sqrt()
        };
        let before = energy(&s);
        // Another strip soloed keeps nothing of it out, and a track that is muted stays out.
        s.create.project.strips[2].solo = true;
        let p = &mut s.create.project;
        p.clips.push(Clip { track: 9, ..p.clips[0].clone() });
        p.track_mut(9).mute = true;
        s.with_create(|c, s| c.strip_tool(s, 1, Tool::Bounce));
        s.create.project.strips[2].solo = false;
        for _ in 0..2000 {
            if !s.create.desk.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            s.with_create(|c, s| c.desk_tick(s));
        }
        let p = &s.create.project;
        let clip = p.clips.last().unwrap();
        assert!(matches!(&clip.kind, crate::create::Kind::Audio(path) if path.starts_with(&dir)), "{:?}", clip.kind);
        assert!(p.strips[1].mute && clip.at == 0);
        let after = energy(&s);
        assert!((after / before - 1.0).abs() < 0.05, "{before} then {after}");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
