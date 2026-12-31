//! Control surfaces driving Create: Mackie Control and HUI faders, knobs, mutes, solos, transport and jog, with the
//! channel names and the time on their displays; pad grids with pages for clips, steps, keys, drums and levels.

use std::collections::HashMap;

use djsugar_controllers::surface::{Edge, Hui, HuiEvent, Layout, Mackie, Profile};
use djsugar_studio::param::{ParamId, STRIP_SEND, Slot};

use super::{CHANNEL_KNOB, CHANNEL_PAN, Project, SCALES};

/// Strips a surface shows at once; banks move by this many channels.
pub const STRIPS: usize = 8;
/// Grid rows given to launching clips on the first page, from the top; the rest step in the open pattern.
const CLIP_ROWS: u8 = 6;
/// Mackie buttons: the first of each row of eight, then single ones.
const REC_ARM: u8 = 0x00;
const SOLO: u8 = 0x08;
const MUTE: u8 = 0x10;
const SELECT: u8 = 0x18;
const KNOB_PRESS: u8 = 0x20;
/// What the eight knobs turn: sends, pans, the open channel's instrument.
const TO_SEND: u8 = 0x29;
const TO_PAN: u8 = 0x2A;
const TO_INSTRUMENT: u8 = 0x2B;
const BANK_LEFT: u8 = 0x2E;
const BANK_RIGHT: u8 = 0x2F;
/// The next eight of the instrument's knobs, and those before.
const LEFT: u8 = 0x62;
const RIGHT: u8 = 0x63;
const ONE_LEFT: u8 = 0x30;
const ONE_RIGHT: u8 = 0x31;
const SAVE: u8 = 0x50;
const UNDO: u8 = 0x51;
const MARKER: u8 = 0x54;
const CYCLE: u8 = 0x56;
const CLICK: u8 = 0x59;
const REWIND: u8 = 0x5B;
const FORWARD: u8 = 0x5C;
const STOP: u8 = 0x5D;
const PLAY: u8 = 0x5E;
const RECORD: u8 = 0x5F;
const UP: u8 = 0x60;
const DOWN: u8 = 0x61;
const BEATS_LED: u8 = 0x72;
/// The fader past the eight.
const MASTER: u8 = 8;
/// HUI's transport zone and its switches.
const HUI_TRANSPORT: u8 = 0x0E;
/// Digits of the time display.
const DIGITS: usize = 10;

/// What a surface asks of Create, channels already counted from the bank shown.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Volume(usize, f32),
    /// A channel's pan turned by this much of its travel; pressed, back to the middle.
    Pan(usize, f32),
    Centre(usize),
    /// Another knob turned by this much of its travel; pressed (none), back to where it starts.
    Turn(ParamId, Option<f32>),
    Master(f32),
    Mute(usize),
    Solo(usize),
    Select(usize),
    Play,
    Stop,
    Record,
    /// Steps the song's start moves.
    Jog(i8),
    /// The track's n-th clip launched or stopped.
    Launch(usize, usize),
    /// A step of the open pattern's channel (none for the open one) turned on or off.
    Step(Option<usize>, usize),
    /// Another of Create's actions, by the name MIDI learn knows it by.
    Do(&'static str),
    /// Bytes to answer the surface with at once.
    Reply(Vec<u8>),
}

/// What a surface's eight knobs turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Knobs {
    #[default]
    Pan,
    Send,
    /// The open channel's instrument, from this knob on.
    Instrument(u8),
}

impl Knobs {
    /// The knob of the project that surface knob `n` turns, `channel` being the one it stands under.
    fn id(self, p: &Project, open: usize, channel: usize, n: u8) -> Option<ParamId> {
        match self {
            Knobs::Pan => Some(ParamId::new(u16::try_from(channel).ok()?, Slot::Source, CHANNEL_PAN)),
            Knobs::Send => {
                let strip = p.channels.get(channel)?.strip;
                Some(ParamId::new(strip as u16, Slot::Strip, STRIP_SEND))
            }
            Knobs::Instrument(from) => {
                let i = CHANNEL_KNOB.checked_add(from)?.checked_add(n)?;
                Some(ParamId::new(u16::try_from(open).ok()?, Slot::Source, i))
            }
        }
        .filter(|id| p.learned(*id).is_some())
    }
}

/// What a grid's pads are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    /// Clips on the upper rows, the open channel's steps on the lower two.
    #[default]
    Clips,
    /// A channel a row, its steps along it.
    Steps,
    /// Keys in the project's scale, each row a fourth or so up.
    Keys,
    /// The rack's first sixteen channels to hit, and to mute beside them, the last one's steps above.
    Drums,
    /// A channel a column, its level up it.
    Levels,
}

impl Page {
    pub const ALL: [Page; 5] = [Page::Clips, Page::Steps, Page::Keys, Page::Drums, Page::Levels];
}

/// The key pad (`row`, `col`) plays on the keys page: `row` starts three notes of the scale over the one below.
pub fn grid_key(root: u8, scale: usize, row: u8, col: u8) -> Option<u8> {
    let steps = SCALES.get(scale)?.1;
    // Twelve to the octave, a row starts a fourth up as strings do.
    let up = if steps.len() == 12 { 5 } else { 3.min(steps.len() - 1) };
    let n = usize::from(row) * up + usize::from(col);
    let key = 36 + usize::from(root % 12) + n / steps.len() * 12 + usize::from(steps[n % steps.len()]);
    u8::try_from(key).ok().filter(|k| *k < 128)
}

/// The rack channel pad (`row`, `col`) hits on the drums page, from the lower left corner.
fn grid_drum(row: u8, col: u8) -> Option<u8> {
    (row < 4 && col < 4).then_some(row * 4 + col)
}

/// What Create shows on a surface, for [`Surfaces::show`].
pub struct Shown<'a> {
    pub project: &'a Project,
    pub pattern: usize,
    pub channel: usize,
    pub playing: bool,
    pub recording: bool,
    pub looping: bool,
    pub click: bool,
    /// The open pattern's step playing.
    pub step: Option<usize>,
    /// Bar, beat and sixteenth the music is at, from 1.
    pub at: (u32, u32, u32),
    /// Each strip's level now, 0 to 1.
    pub peaks: &'a [f32],
}

/// The surfaces' banks and pages, and what each was last sent, so only changes go out.
#[derive(Debug, Default)]
pub struct Surfaces {
    bank: usize,
    hui: HashMap<String, Hui>,
    pages: HashMap<String, Page>,
    knobs: Knobs,
    /// The project's knobs the surface's eight turn, as last shown.
    turns: [Option<ParamId>; STRIPS],
    /// Steps scrolled along on the steps page.
    along: usize,
    sent: HashMap<String, HashMap<u32, Vec<u8>>>,
}

impl Surfaces {
    /// The first channel the eight strips show.
    pub fn first(&self) -> usize {
        self.bank
    }

    /// Moves the eight strips `by` channels.
    pub fn shift(&mut self, by: isize) {
        self.bank = self.bank.saturating_add_signed(by);
    }

    pub fn page(&self, port: &str) -> Page {
        self.pages.get(port).copied().unwrap_or_default()
    }

    /// A fader of `port` moved to no effect: it is told its place anew.
    pub fn fader_moved(&mut self, port: &str, [status, ..]: [u8; 3]) {
        if status & 0xF0 == 0xE0
            && let Some(shown) = self.sent.get_mut(port)
        {
            shown.remove(&u32::from(status));
        }
    }

    /// A port gone: it is shown everything anew when it comes back.
    pub fn forget(&mut self, gone: impl Fn(&str) -> bool) {
        self.sent.retain(|p, _| !gone(p));
    }

    /// The key a pad of `port` plays at once, before the screen sees it: its MIDI channel and key.
    pub fn plays(&self, port: &str, layout: Layout, p: &Project, note: u8) -> Option<(u8, u8)> {
        let (row, col) = layout.pad(note)?;
        match self.page(port) {
            Page::Keys => grid_key(p.root, p.scale, row, col).map(|k| (0, k)),
            Page::Drums => grid_drum(row, col).map(|n| (9, super::keys::PAD_KEY + n)),
            _ => None,
        }
    }

    /// What one message from `port` asks for.
    pub fn read(&mut self, port: &str, profile: Profile, m: [u8; 3]) -> Vec<Act> {
        let bank = self.bank;
        let on = |first: u8, id: u8| bank + usize::from(id - first);
        match profile {
            Profile::Mackie => match Mackie::read(&m) {
                Some(Mackie::Fader { strip, value }) => {
                    // The fader is where the hand put it: no echo to fight it.
                    self.mark(port, 0xE0 | u32::from(strip), Mackie::fader(strip, value).to_vec());
                    if strip == MASTER { vec![Act::Master(value)] } else { vec![Act::Volume(on(0, strip), value)] }
                }
                Some(Mackie::Knob { strip, step }) => match (self.knobs, self.turns.get(usize::from(strip))) {
                    (Knobs::Pan, _) => vec![Act::Pan(on(0, strip), f32::from(step) / 64.0)],
                    (_, Some(&Some(id))) => vec![Act::Turn(id, Some(f32::from(step) / 64.0))],
                    _ => Vec::new(),
                },
                Some(Mackie::Jog { step }) => vec![Act::Jog(step)],
                Some(Mackie::Button { id, down: true }) => match id {
                    REC_ARM..SOLO => vec![Act::Select(on(REC_ARM, id)), Act::Record],
                    SOLO..MUTE => vec![Act::Solo(on(SOLO, id))],
                    MUTE..SELECT => vec![Act::Mute(on(MUTE, id))],
                    SELECT..KNOB_PRESS => vec![Act::Select(on(SELECT, id))],
                    KNOB_PRESS..=0x27 => match (self.knobs, self.turns[usize::from(id - KNOB_PRESS)]) {
                        (Knobs::Pan, _) => vec![Act::Centre(on(KNOB_PRESS, id))],
                        (_, Some(id)) => vec![Act::Turn(id, None)],
                        _ => Vec::new(),
                    },
                    TO_PAN => self.layer(Knobs::Pan),
                    TO_SEND => self.layer(Knobs::Send),
                    TO_INSTRUMENT => self.layer(Knobs::Instrument(0)),
                    LEFT | RIGHT => match self.knobs {
                        Knobs::Instrument(from) if id == LEFT => {
                            self.layer(Knobs::Instrument(from.saturating_sub(STRIPS as u8)))
                        }
                        // On only while there are more.
                        Knobs::Instrument(from) if self.turns[STRIPS - 1].is_some() => {
                            self.layer(Knobs::Instrument(from.saturating_add(STRIPS as u8)))
                        }
                        _ => Vec::new(),
                    },
                    BANK_LEFT => self.bank(-(STRIPS as isize)),
                    BANK_RIGHT => self.bank(STRIPS as isize),
                    ONE_LEFT => self.bank(-1),
                    ONE_RIGHT => self.bank(1),
                    SAVE => vec![Act::Do("save")],
                    UNDO => vec![Act::Do("undo")],
                    MARKER => vec![Act::Do("marker")],
                    CYCLE => vec![Act::Do("loop")],
                    CLICK => vec![Act::Do("click")],
                    REWIND => vec![Act::Do("song back")],
                    FORWARD => vec![Act::Do("song on")],
                    UP => vec![Act::Do("pattern back")],
                    DOWN => vec![Act::Do("pattern next")],
                    STOP => vec![Act::Stop],
                    PLAY => vec![Act::Play],
                    RECORD => vec![Act::Record],
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            },
            Profile::Hui => match self.hui.entry(port.to_string()).or_default().read(&m) {
                Some(HuiEvent::Ping) => vec![Act::Reply(Hui::PONG.to_vec())],
                Some(HuiEvent::Fader { strip, value }) => {
                    self.mark(port, 0xE0 | u32::from(strip), Hui::fader(strip, value).concat());
                    vec![Act::Volume(on(0, strip), value)]
                }
                Some(HuiEvent::Knob { strip, step }) => vec![Act::Pan(on(0, strip), f32::from(step) / 64.0)],
                Some(HuiEvent::Switch { zone, port: sw, down: true }) => match (zone, sw) {
                    (0..8, 1) => vec![Act::Select(on(0, zone))],
                    (0..8, 2) => vec![Act::Mute(on(0, zone))],
                    (0..8, 3) => vec![Act::Solo(on(0, zone))],
                    (HUI_TRANSPORT, 1) => vec![Act::Do("song back")],
                    (HUI_TRANSPORT, 2) => vec![Act::Do("song on")],
                    (HUI_TRANSPORT, 3) => vec![Act::Stop],
                    (HUI_TRANSPORT, 4) => vec![Act::Play],
                    (HUI_TRANSPORT, 5) => vec![Act::Record],
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            },
            Profile::Grid(layout) => self.grid(port, layout, m),
            Profile::Keys => Vec::new(),
        }
    }

    fn grid(&mut self, port: &str, layout: Layout, m: [u8; 3]) -> Vec<Act> {
        match layout.edge(m) {
            Some((_, false)) => return Vec::new(),
            Some((Edge::Side(n), true)) => {
                return match n {
                    0..5 => {
                        self.pages.insert(port.to_string(), Page::ALL[usize::from(n)]);
                        Vec::new()
                    }
                    5 => vec![Act::Record],
                    6 => vec![Act::Stop],
                    _ => vec![Act::Play],
                };
            }
            Some((Edge::Top(n), true)) => {
                return match n {
                    0 => vec![Act::Do("pattern back")],
                    1 => vec![Act::Do("pattern next")],
                    2 | 3 if self.page(port) == Page::Steps => {
                        self.along = if n == 2 { self.along.saturating_sub(8) } else { self.along + 8 };
                        Vec::new()
                    }
                    2 => self.bank(-(STRIPS as isize)),
                    3 => self.bank(STRIPS as isize),
                    4 => vec![Act::Do("loop")],
                    5 => vec![Act::Do("click")],
                    6 => vec![Act::Do("undo")],
                    _ => vec![Act::Do("beat")],
                };
            }
            None => {}
        }
        let [status, note, vel] = m;
        if status & 0xF0 != 0x90 || vel == 0 {
            return Vec::new();
        }
        let Some((row, col)) = layout.pad(note) else { return Vec::new() };
        let bank = self.bank;
        let (up, right) = (usize::from(row), usize::from(col));
        match self.page(port) {
            Page::Clips if row >= 8 - CLIP_ROWS => vec![Act::Launch(bank + right, 7 - up)],
            Page::Clips => vec![Act::Step(None, (1 - up) * 8 + right)],
            Page::Steps => vec![Act::Step(Some(bank + 7 - up), self.along + right)],
            Page::Levels => vec![Act::Volume(bank + right, (up + 1) as f32 / 8.0)],
            Page::Drums => match grid_drum(row, col) {
                // Hit at once by the sink; the screen opens it, for its steps above.
                Some(n) => vec![Act::Select(usize::from(n))],
                None if row >= 4 => vec![Act::Step(None, (7 - up) * 8 + right)],
                None => vec![Act::Mute(up * 4 + right - 4)],
            },
            Page::Keys => Vec::new(),
        }
    }

    fn layer(&mut self, knobs: Knobs) -> Vec<Act> {
        self.knobs = knobs;
        Vec::new()
    }

    fn bank(&mut self, by: isize) -> Vec<Act> {
        self.shift(by);
        Vec::new()
    }

    /// Counts `bytes` as what `port` shows under `key`; true when that is news.
    fn mark(&mut self, port: &str, key: u32, bytes: Vec<u8>) -> bool {
        let shown = self.sent.entry(port.to_string()).or_default();
        if shown.get(&key) == Some(&bytes) {
            return false;
        }
        shown.insert(key, bytes);
        true
    }

    /// What `port` needs sent to show Create as it is now; nothing it already shows.
    pub fn show(&mut self, port: &str, profile: Profile, now: &Shown) -> Vec<Vec<u8>> {
        let mut all: Vec<(u32, Vec<u8>)> = Vec::new();
        match profile {
            Profile::Mackie => {
                self.turns = std::array::from_fn(|n| self.knobs.id(now.project, now.channel, self.bank + n, n as u8));
                for (id, on) in [
                    (TO_PAN, self.knobs == Knobs::Pan),
                    (TO_SEND, self.knobs == Knobs::Send),
                    (TO_INSTRUMENT, matches!(self.knobs, Knobs::Instrument(_))),
                ] {
                    all.push((u32::from(id), Mackie::light(id, on, false).to_vec()));
                }
                self.show_strips(now, true, &mut all);
                let master = now.project.strips.first().map_or(0.0, |s| s.volume);
                all.push((0xE0 | u32::from(MASTER), Mackie::fader(MASTER, master).to_vec()));
                let (bar, beat, step) = now.at;
                let time = format!("{bar:>3}{beat:>2}{step:>2}   ");
                for (i, c) in time.chars().take(DIGITS).enumerate() {
                    let at = (DIGITS - 1 - i) as u8;
                    all.push((0x40 + u32::from(at), Mackie::digit(at, c, matches!(i, 2 | 4)).to_vec()));
                }
                for (id, on) in [(CYCLE, now.looping), (CLICK, now.click), (BEATS_LED, true)] {
                    all.push((u32::from(id), Mackie::light(id, on, false).to_vec()));
                }
                // Meters fall by themselves, so a level is sent each time it moves.
                for s in 0..STRIPS {
                    let strip = now.project.channels.get(self.bank + s).map(|c| c.strip);
                    let level = strip.and_then(|i| now.peaks.get(i)).copied().unwrap_or(0.0);
                    all.push((0x2000 + s as u32, Mackie::meter(s as u8, level.sqrt()).to_vec()));
                }
            }
            Profile::Hui => self.show_strips(now, false, &mut all),
            Profile::Grid(layout) => self.show_grid(port, layout, now, &mut all),
            Profile::Keys => {}
        }
        all.into_iter().filter(|(k, b)| self.mark(port, *k, b.clone())).map(|(_, b)| b).collect()
    }

    fn show_strips(&self, now: &Shown, mackie: bool, all: &mut Vec<(u32, Vec<u8>)>) {
        for s in 0..STRIPS {
            let n = self.bank + s;
            let c = now.project.channels.get(n);
            let (vol, pan, mute, solo, name) =
                c.map_or((0.0, 0.0, false, false, ""), |c| (c.volume, c.pan, c.mute, c.solo, c.name.as_str()));
            let s8 = s as u8;
            let open = c.is_some() && n == now.channel;
            if mackie {
                all.push((0xE0 | u32::from(s8), Mackie::fader(s8, vol).to_vec()));
                for (first, on) in [(MUTE, mute), (SOLO, solo), (SELECT, open), (REC_ARM, open && now.recording)] {
                    all.push((u32::from(first + s8), Mackie::light(first + s8, on, false).to_vec()));
                }
                let turned = self.turns[s].filter(|_| self.knobs != Knobs::Pan);
                let ring = match (self.knobs, turned.and_then(|id| now.project.learned(id))) {
                    (Knobs::Pan, _) if c.is_some() => Mackie::ring(s8, 1, (pan + 1.0) / 2.0),
                    // Filled up from the left, as a level is.
                    (_, Some(v)) => Mackie::ring(s8, 2, v),
                    _ => [0xB0, 0x30 + s8, 0],
                };
                all.push((0x30 + 0x3000 + u32::from(s8), ring.to_vec()));
                let cell = |t: &str| format!("{t:<7}").chars().take(7).collect::<String>();
                all.push((0x1000 + u32::from(s8), Mackie::display(s8 * 7, &cell(name), false)));
                // Under the name, what the knob there turns or stands at.
                let side = match (pan * 100.0).round() as i32 {
                    _ if self.knobs != Knobs::Pan => {
                        let name = |id| now.project.knob(id).map_or("", |k| k.desc.name);
                        turned.map_or_else(String::new, |id| {
                            if self.knobs == Knobs::Send { "Send".into() } else { name(id).into() }
                        })
                    }
                    _ if c.is_none() => String::new(),
                    0 => "C".into(),
                    v if v < 0 => format!("L{}", -v),
                    v => format!("R{v}"),
                };
                all.push((0x1100 + u32::from(s8), Mackie::display(56 + s8 * 7, &cell(&side), false)));
            } else {
                all.push((0xE0 | u32::from(s8), Hui::fader(s8, vol).concat()));
                for (sw, on) in [(1, open), (2, mute), (3, solo)] {
                    all.push((0x100 + u32::from(s8) * 8 + u32::from(sw), Hui::light(s8, sw, on).concat()));
                }
            }
        }
        let transport = [(STOP, 3, !now.playing), (PLAY, 4, now.playing), (RECORD, 5, now.recording)];
        for (id, sw, on) in transport {
            if mackie {
                all.push((u32::from(id), Mackie::light(id, on, false).to_vec()));
            } else {
                all.push((0x200 + sw, Hui::light(HUI_TRANSPORT, sw as u8, on).concat()));
            }
        }
    }

    fn show_grid(&self, port: &str, layout: Layout, now: &Shown, all: &mut Vec<(u32, Vec<u8>)>) {
        let p = now.project;
        // Step on, playhead, clip, clip launched, faint, root key.
        let [step_on, head, clip, launched, faint, root] = match layout {
            Layout::Tens => [5, 13, 45, 21, 1, 53],
            Layout::Eights => [3, 5, 5, 1, 0, 3],
        };
        let mut pads = [[0u8; 8]; 8];
        let pat = p.patterns.get(now.pattern);
        let steps = |c: usize| pat.and_then(|x| x.steps.get(c));
        let lit = |c: usize, k: usize| {
            let on = steps(c).and_then(|s| s.get(k)).is_some_and(|v| *v > 0);
            if now.step == Some(k) {
                head
            } else if on {
                step_on
            } else {
                0
            }
        };
        let page = self.page(port);
        for (row, line) in pads.iter_mut().enumerate() {
            for (col, colour) in line.iter_mut().enumerate() {
                *colour = match page {
                    Page::Clips if row >= usize::from(8 - CLIP_ROWS) => p
                        .clips
                        .iter()
                        .filter(|c| c.track == self.bank + col)
                        .nth(7 - row)
                        .map_or(0, |c| if c.launched { launched } else { clip }),
                    Page::Clips => lit(now.channel, (1 - row) * 8 + col),
                    Page::Steps => {
                        let (c, k) = (self.bank + 7 - row, self.along + col);
                        let there = steps(c).is_some_and(|s| k < s.len());
                        if !there { 0 } else { lit(c, k).max(if k.is_multiple_of(4) { faint } else { 0 }) }
                    }
                    Page::Keys => match grid_key(p.root, p.scale, row as u8, col as u8) {
                        Some(k) if k % 12 == p.root % 12 => root,
                        Some(_) => faint,
                        None => 0,
                    },
                    Page::Drums => match grid_drum(row as u8, col as u8).map(usize::from) {
                        Some(n) if n >= p.channels.len() => 0,
                        Some(n) if n == now.channel => step_on,
                        Some(n) => {
                            let hit = now.step.is_some_and(|k| steps(n).and_then(|s| s.get(k)).is_some_and(|v| *v > 0));
                            if hit { head } else { clip }
                        }
                        None if row >= 4 => lit(now.channel, (7 - row) * 8 + col),
                        None => p.channels.get(row * 4 + col - 4).map_or(0, |c| if c.mute { faint } else { launched }),
                    },
                    Page::Levels => p.channels.get(self.bank + col).map_or(0, |c| {
                        let on = (c.volume * 8.0).round() as usize > row;
                        if !on {
                            0
                        } else if c.mute {
                            faint
                        } else {
                            launched
                        }
                    }),
                };
            }
        }
        for (row, line) in pads.iter().enumerate() {
            for (col, &colour) in line.iter().enumerate() {
                all.push(((row * 8 + col) as u32, layout.light(row as u8, col as u8, colour).to_vec()));
            }
        }
        for n in 0..8u8 {
            let side = match n {
                0..5 if Page::ALL[usize::from(n)] == page => clip,
                5 if now.recording => step_on,
                7 if now.playing => launched,
                _ => faint,
            };
            let top = match n {
                4 if now.looping => clip,
                5 if now.click => clip,
                _ => faint,
            };
            all.push((0x100 + u32::from(n), layout.light_edge(Edge::Side(n), side).concat()));
            all.push((0x200 + u32::from(n), layout.light_edge(Edge::Top(n), top).concat()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(p: &Project) -> Shown<'_> {
        Shown {
            project: p,
            pattern: 0,
            channel: 0,
            playing: false,
            recording: false,
            looping: false,
            click: false,
            step: None,
            at: (1, 1, 1),
            peaks: &[],
        }
    }

    #[test]
    fn a_mackie_surface_moves_the_mixer_and_transport_and_names_the_channels() {
        let mut s = Surfaces::default();
        let mut p = Project::default();
        let [lo, hi] = [Mackie::fader(2, 0.5)[1], Mackie::fader(2, 0.5)[2]];
        let acts = s.read("X-Touch", Profile::Mackie, [0xE2, lo, hi]);
        assert!(matches!(acts[..], [Act::Volume(2, v)] if (v - 0.5).abs() < 1e-3), "{acts:?}");
        assert!(matches!(s.read("X-Touch", Profile::Mackie, [0xE8, lo, hi])[..], [Act::Master(_)]));
        assert_eq!(s.read("X-Touch", Profile::Mackie, [0x90, MUTE + 1, 0x7F]), [Act::Mute(1)]);
        assert_eq!(s.read("X-Touch", Profile::Mackie, [0x90, SELECT + 3, 0x7F]), [Act::Select(3)]);
        assert_eq!(s.read("X-Touch", Profile::Mackie, [0x90, CYCLE, 0x7F]), [Act::Do("loop")]);
        assert_eq!(s.read("X-Touch", Profile::Mackie, [0xB0, 0x11, 0x42]), [Act::Pan(1, -2.0 / 64.0)]);
        assert_eq!(s.read("X-Touch", Profile::Mackie, [0x90, PLAY, 0x7F]), [Act::Play]);
        let out = s.show("X-Touch", Profile::Mackie, &shown(&p));
        let name = Mackie::display(0, &format!("{:<7}", p.channels[0].name), false);
        assert!(out.contains(&name), "the first strip is named");
        assert!(out.contains(&Mackie::digit(7, '1', true).to_vec()), "bar 1 on the time display");
        assert!(s.show("X-Touch", Profile::Mackie, &shown(&p)).is_empty(), "nothing new, nothing sent");
        p.channels[0].mute = true;
        assert_eq!(s.show("X-Touch", Profile::Mackie, &shown(&p)), [Mackie::light(MUTE, true, false).to_vec()]);
        s.fader_moved("X-Touch", [0xE1, 0, 0]);
        assert_eq!(s.show("X-Touch", Profile::Mackie, &shown(&p)), [Mackie::fader(1, p.channels[1].volume).to_vec()]);
        s.read("X-Touch", Profile::Mackie, [0x90, BANK_RIGHT, 0x7F]);
        assert_eq!(s.read("X-Touch", Profile::Mackie, [0x90, SOLO, 0x7F]), [Act::Solo(STRIPS)]);
        s.read("X-Touch", Profile::Mackie, [0x90, ONE_LEFT, 0x7F]);
        assert_eq!(s.first(), STRIPS - 1);
    }

    #[test]
    fn the_eight_knobs_turn_pans_sends_or_the_open_instrument_in_pages() {
        let mut s = Surfaces::default();
        let p = Project::default();
        let bass = Shown { channel: 4, ..shown(&p) };
        let press = |s: &mut Surfaces, id: u8| s.read("X", Profile::Mackie, [0x90, id, 0x7F]);
        s.show("X", Profile::Mackie, &bass);
        press(&mut s, TO_INSTRUMENT);
        let out = s.show("X", Profile::Mackie, &bass);
        assert!(out.contains(&Mackie::light(TO_INSTRUMENT, true, false).to_vec()));
        let knob = |n: u8| ParamId::new(4, Slot::Source, CHANNEL_KNOB + n);
        let name = p.knob(knob(0)).unwrap().desc.name;
        let cell: String = format!("{name:<7}").chars().take(7).collect();
        assert!(out.contains(&Mackie::display(56, &cell, false)), "the knob's own name stands under it");
        assert_eq!(s.read("X", Profile::Mackie, [0xB0, 0x12, 0x04]), [Act::Turn(knob(2), Some(4.0 / 64.0))]);
        press(&mut s, RIGHT);
        s.show("X", Profile::Mackie, &bass);
        assert_eq!(press(&mut s, KNOB_PRESS + 1), [Act::Turn(knob(9), None)]);
        press(&mut s, TO_SEND);
        s.show("X", Profile::Mackie, &bass);
        assert!(s.read("X", Profile::Mackie, [0xB0, 0x10, 0x04]).is_empty(), "no send, nothing to turn");
        press(&mut s, TO_PAN);
        assert_eq!(s.read("X", Profile::Mackie, [0xB0, 0x10, 0x04]), [Act::Pan(0, 4.0 / 64.0)]);
    }

    #[test]
    fn hui_answers_its_ping_and_reads_its_zones() {
        let mut s = Surfaces::default();
        assert_eq!(s.read("HUI", Profile::Hui, [0x90, 0, 0]), [Act::Reply(Hui::PONG.to_vec())]);
        s.read("HUI", Profile::Hui, [0xB0, 0x0F, HUI_TRANSPORT]);
        assert_eq!(s.read("HUI", Profile::Hui, [0xB0, 0x2F, 0x44]), [Act::Play]);
    }

    #[test]
    fn a_grid_launches_clips_above_and_steps_in_below() {
        let mut s = Surfaces::default();
        let grid = Profile::Grid(Layout::Tens);
        assert_eq!(s.read("Launchpad", grid, Layout::Tens.light(7, 0, 1)), [Act::Launch(0, 0)]);
        assert_eq!(s.read("Launchpad", grid, Layout::Tens.light(0, 3, 1)), [Act::Step(None, 11)]);
        let mut p = Project::default();
        p.patterns[0].steps[0][2] = 100;
        let out = s.show("Launchpad", grid, &shown(&p));
        assert!(out.contains(&Layout::Tens.light(1, 2, 5).to_vec()), "the step on is lit");
        assert!(out.contains(&Layout::Tens.light(7, 0, 45).to_vec()), "the first track's clip is shown");
    }

    #[test]
    fn a_grids_side_buttons_turn_its_pages() {
        let mut s = Surfaces::default();
        let (grid, l) = (Profile::Grid(Layout::Tens), Layout::Tens);
        let mut p = Project { root: 0, scale: 1, ..Project::default() };
        let page = |s: &mut Surfaces, n: u8| assert!(s.read("LP", grid, l.light_edge(Edge::Side(n), 1)[0]).is_empty());
        page(&mut s, 1);
        assert_eq!(s.read("LP", grid, l.light(7, 4, 1)), [Act::Step(Some(0), 4)]);
        s.read("LP", grid, l.light_edge(Edge::Top(3), 1)[0]);
        assert_eq!(s.read("LP", grid, l.light(5, 0, 1)), [Act::Step(Some(2), 8)], "the next eight steps");
        page(&mut s, 2);
        assert_eq!(s.plays("LP", Layout::Tens, &p, l.light(0, 0, 1)[1]), Some((0, 36)));
        assert_eq!(s.plays("LP", Layout::Tens, &p, l.light(1, 0, 1)[1]), Some((0, 41)), "a fourth up, in C major");
        assert!(s.show("LP", grid, &shown(&p)).contains(&l.light(0, 7, 53).to_vec()), "the octave is lit");
        page(&mut s, 3);
        assert_eq!(s.plays("LP", Layout::Tens, &p, l.light(1, 1, 1)[1]), Some((9, 41)));
        assert_eq!(s.read("LP", grid, l.light(1, 6, 1)), [Act::Mute(6)]);
        assert_eq!(s.read("LP", grid, l.light(7, 2, 1)), [Act::Step(None, 2)]);
        page(&mut s, 4);
        assert_eq!(s.read("LP", grid, l.light(3, 1, 1)), [Act::Volume(1, 0.5)]);
        p.channels[1].volume = 0.5;
        let out = s.show("LP", grid, &shown(&p));
        assert!(out.contains(&l.light(3, 1, 21).to_vec()) && out.contains(&l.light(4, 1, 0).to_vec()));
        for (n, (name, _)) in SCALES.iter().enumerate() {
            assert!((0..8).all(|r| (0..8).all(|c| grid_key(11, n, r, c).is_some())), "{name}");
        }
    }
}
