//! The wavetable page of the SOUND section: the open channel's deep synth an oscillator at a time, its table drawn
//! as cycles one behind the other with where it is read, the tables to pick from, taking one in from a sound file,
//! the copies stacked on a note, the filter it goes through, and what moves it all.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use djsugar_studio::instrument::deep::at;
use djsugar_studio::instrument::deep::filter::{Knobs, response};
use djsugar_studio::instrument::deep::osc::Stack;
use djsugar_studio::instrument::deep::patch::{ENVS, FILTERS, LFOS, OSCS, ROWS, source, target};
use djsugar_studio::instrument::wavetable::{Cut, OWN, Sheet, TABLES, Table};
use djsugar_studio::instrument::{InstrumentSpec, Kind};
use djsugar_studio::param::{ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::fxui::{Dial, Item, Over, dial};
use super::fxui_pics::trace;
use super::kit::{self, Icon, S1, S2, S3};
use super::mixer::TINY;
use super::wave_draw::Draw;
use super::{BROWSE, Cr, Create, Grab, SMALL, SOUND, SUGAR, TOUCH, capital, fade, hit, say, stem};
use crate::create::look;
use crate::create::{CHANNEL_KNOB, Sound, tables};
use crate::state::{State, Target};

/// What a press on the wavetable page touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wt {
    /// The page itself, in place of the presets.
    Page,
    /// An oscillator, and what of it is shown: see [`PARTS`].
    Osc(u8),
    Part(u8),
    /// The list of tables, one of them, and the one beside.
    Tables,
    Table(u8),
    Beside(i8),
    /// The channel's own table drawn on; a sound file asked for from the browser, the one picked there taken, cut
    /// another way, and the table written as a file.
    Draw,
    Import,
    Take,
    Cut(u8),
    Keep,
    /// What is moved, of [`MOVED`], and by what, of [`MOVERS`].
    Moved(u8),
    Mover(u8),
    /// On the drawing page.
    On(super::wave_draw::Dr),
}

const PARTS: [&str; 4] = ["Table", "Copies", "Filter", "Motion"];
const COPIES: u8 = 1;
const FILTER: u8 = 2;
const MOTION: u8 = 3;

/// What the motion part moves.
const MOVED: [&str; 6] = ["Position", "Warp", "Level", "Detune", "Pitch", "Cutoff"];
/// What it moves it by, each with its source in the synth's matrix.
const MOVERS: [(&str, usize); 11] = [
    ("LFO 1", source::LFO),
    ("LFO 2", source::LFO + 1),
    ("LFO 3", source::LFO + 2),
    ("Env 2", source::ENV + 1),
    ("Env 3", source::ENV + 2),
    ("Velocity", source::VELOCITY),
    ("Key", source::KEY),
    ("Random", source::RANDOM),
    ("Pressure", source::PRESSURE),
    ("Slide", source::SLIDE),
    ("Macro 1", source::MACRO),
];
/// Where a mover's amount starts.
const AMOUNT: f32 = 0.5;

/// The room the tallest part's knobs take under the picture.
const KNOBS_NEED: f32 = 380.0;

/// A tile of the list of tables, and the points of a wave drawn in one and in the picture.
const TILE: (f32, f32) = (132.0, 60.0);
const TILE_POINTS: usize = 40;
const POINTS: usize = 56;
/// The most cycles drawn one behind the other.
const BEHIND: usize = 24;
/// The harmonics a drawn wave is good for.
const FINE: f32 = 64.0;

/// A table as it is drawn.
#[derive(Clone)]
pub(super) enum Shown {
    Ready(&'static Table),
    Own(Arc<Sheet>),
}

impl Shown {
    fn frames(&self) -> usize {
        match self {
            Shown::Ready(t) => t.frames(),
            Shown::Own(w) => w.len(),
        }
    }

    /// Cycle `i` at `u` of its length.
    fn point(&self, i: usize, u: f32) -> f32 {
        match self {
            Shown::Ready(t) => {
                let c = t.cycle(i, Table::level(FINE));
                c[(u * (c.len() - 1) as f32) as usize]
            }
            Shown::Own(w) => w.at(i, u),
        }
    }

    /// At place `at` (0 to 1) through the table, between two cycles as the synth reads it.
    fn between(&self, at: f32, u: f32) -> f32 {
        let x = at.clamp(0.0, 1.0) * (self.frames() - 1) as f32;
        let (i, f) = (x as usize, x.fract());
        self.point(i, u) + (self.point((i + 1).min(self.frames() - 1), u) - self.point(i, u)) * f
    }
}

/// What a file is read for.
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    /// To draw the table a channel plays from it.
    Look,
    /// To be the own table of a channel, by its id, and an oscillator; of a new channel without one.
    Take(Option<u16>, usize),
}

/// A file being read off the screen's thread.
#[derive(Debug)]
struct Job {
    ask: Ask,
    path: PathBuf,
    got: Arc<Mutex<Option<Result<Sheet, String>>>>,
}

/// A file taken for the channel with this id, and whether it could be cut so.
#[derive(Clone, Debug)]
struct Taken {
    channel: u16,
    path: PathBuf,
    cut: Cut,
    failed: bool,
}

/// The page's own state, one field of [`Create`].
#[derive(Debug, Default)]
pub struct Page {
    shown: bool,
    pub(super) osc: usize,
    part: u8,
    /// The list of tables is open, and how far it is scrolled.
    list: bool,
    scroll: f32,
    moved: u8,
    mover: usize,
    /// The next sound picked in the browser is wanted as a table.
    asked: bool,
    job: Option<Job>,
    /// The table in the file last looked at; none for one that has none.
    file: Option<(PathBuf, Option<Arc<Sheet>>)>,
    /// The file last taken, to cut it another way.
    from: Option<Taken>,
    /// Where the list was last drawn.
    room: Rect,
    /// The filter's curve and the knobs it was worked out for.
    curve: Option<([f32; 7], Vec<f32>)>,
    pub(super) draw: Draw,
}

impl Page {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Whether a sound picked in the browser is wanted here.
    pub(super) fn asked(&self) -> bool {
        self.asked
    }
}

/// Oscillator `o`'s knob `k`.
const fn knob(o: usize, k: usize) -> usize {
    at::OSC + o * at::PER_OSC + k
}

/// A knob's name without the part it belongs to, which the page already says.
fn short(name: &str) -> String {
    if name.ends_with(" warp amount") {
        return "Warp by".to_owned();
    }
    let part = |p: &&str| name.strip_prefix(*p)?.strip_prefix(|c: char| c.is_ascii_digit())?.strip_prefix(' ');
    let osc = name.strip_prefix(['A', 'B', 'C', 'D']).and_then(|n| n.strip_prefix(' '));
    capital(["Filter ", "Envelope ", "LFO "].iter().find_map(part).or(osc).unwrap_or(name))
}

/// Whether source `s` moves things both ways about where they stand.
fn swings(s: usize) -> bool {
    (source::LFO..source::LFO + LFOS).contains(&s)
        || matches!(s, source::KEY | source::RANDOM | source::BEND | source::DRIFT)
}

impl Create {
    /// The open channel's instrument, when it is the deep synth.
    pub(super) fn deep(&self) -> Option<InstrumentSpec> {
        self.project.channels.get(self.channel)?.spec().filter(|s| matches!(s.kind, Kind::Deep { .. }))
    }

    pub(super) fn wave_shown(&self) -> bool {
        self.wave.shown && self.deep().is_some()
    }

    /// Shows the page.
    pub(super) fn wave_open(&mut self) {
        (self.wave.shown, self.wave.osc, self.wave.list) = (true, 0, false);
    }

    /// Leaves the page for the presets or the knobs.
    pub(super) fn wave_shut(&mut self) -> bool {
        self.wave.draw.open = false;
        std::mem::take(&mut self.wave.shown)
    }

    /// Escape and Back: the drawing page or the list goes first, then the page. False when none was open.
    pub(super) fn wave_back(&mut self) -> bool {
        if self.section != SOUND || !self.wave_shown() {
            return false;
        }
        if self.fx.over != Over::None {
            self.fx.over = Over::None;
        } else if !self.wave.draw.back() && !std::mem::take(&mut self.wave.list) {
            self.wave.shown = false;
        }
        true
    }

    pub(super) fn wave_chip(&self, p: &mut Painter, s: &mut State, r: Rect) {
        if self.deep().is_some() {
            super::chip(p, s, r, "Wave", self.wave.shown, Cr::Wave(Wt::Page));
        }
    }

    /// The channel's own table, once it is read.
    pub(super) fn own_sheet(&self) -> Option<Arc<Sheet>> {
        match &self.project.channels.get(self.channel)?.sound {
            Sound::Wave(w) => Some(w.clone()),
            Sound::Table(p) => self.wave.file.as_ref().filter(|f| f.0 == *p)?.1.clone(),
            _ => None,
        }
    }

    /// Table `n` of the synth's; the first in place of an own one that is not there, as the synth plays it.
    fn table_shown(&self, n: usize) -> Shown {
        match Table::named(n) {
            Some(t) => Shown::Ready(t),
            None => self.own_sheet().map_or(Shown::Ready(Table::basic()), Shown::Own),
        }
    }

    /// Makes `w` channel `c`'s own table with oscillator `o` on it; its knobs stay when it is the deep synth.
    pub(super) fn put_sheet(&mut self, c: usize, o: usize, w: Arc<Sheet>) {
        let ch = &mut self.project.channels[c];
        let spec = ch.spec().filter(|s| matches!(s.kind, Kind::Deep { .. }));
        let knobs = spec.map(|spec| {
            let mut all: Vec<f32> = (0..spec.descs().len()).map(|i| spec.value(i)).collect();
            all[knob(o, at::TABLE)] = OWN as f32;
            wake(&mut all, o);
            all
        });
        ch.sound = Sound::Wave(w);
        ch.knobs = knobs.unwrap_or_default();
    }

    fn wave_id(&self, i: usize) -> ParamId {
        ParamId::new(self.channel as u16, Slot::Source, CHANNEL_KNOB + i as u8)
    }

    /// Reads `path` off this thread for `ask`; one file at a time.
    fn wave_read(&mut self, ask: Ask, path: &Path, cut: Cut) {
        let got = Arc::new(Mutex::new(None));
        let (put, file, look) = (got.clone(), path.to_owned(), ask == Ask::Look);
        let started = std::thread::Builder::new().name("create-table".into()).spawn(move || {
            // What is only looked at is cut as the synth itself does.
            let read = if look { tables::played(&file) } else { tables::read(&file, cut) };
            if let Ok(mut g) = put.lock() {
                *g = Some(read);
            }
        });
        if started.is_ok() {
            self.wave.job = Some(Job { ask, path: path.to_owned(), got });
        }
    }

    /// Takes the sound file at `path` as the open channel's own table, or as a new channel's when the open one is
    /// not the deep synth.
    pub(super) fn wave_take(&mut self, path: &Path, cut: Cut) {
        let to = self.deep().map(|_| self.project.channels[self.channel].id);
        self.wave.asked = false;
        self.wave_read(Ask::Take(to, self.wave.osc), path, cut);
        if let Some(id) = to {
            self.wave.from = Some(Taken { channel: id, path: path.to_owned(), cut, failed: false });
        }
        (self.wave.shown, self.wave.list, self.section) = (true, false, SOUND);
    }

    /// Takes in what was read, and has the open channel's file read when it is to be drawn.
    pub(super) fn wave_tick(&mut self, s: &mut State) {
        let got = self.wave.job.as_ref().and_then(|j| j.got.lock().ok()?.take());
        if let Some(got) = got
            && let Some(job) = self.wave.job.take()
        {
            self.wave_got(s, job, got);
        }
        if self.wave.job.is_none()
            && self.section == SOUND
            && self.wave_shown()
            && let Sound::Table(p) = &self.project.channels[self.channel].sound
            && self.wave.file.as_ref().is_none_or(|f| f.0 != *p)
        {
            let p = p.clone();
            self.wave_read(Ask::Look, &p, Cut::Auto);
        }
    }

    fn wave_got(&mut self, s: &mut State, job: Job, got: Result<Sheet, String>) {
        let name = stem(&job.path);
        match (job.ask, got) {
            (Ask::Look, got) => self.wave.file = Some((job.path, got.ok().map(Arc::new))),
            (Ask::Take(..), Err(e)) => {
                say(s, format!("{name}: {e}"));
                // The other ways to cut it stand over the list.
                if let Some(from) = self.wave.from.as_mut().filter(|f| f.path == job.path) {
                    (from.failed, self.wave.list) = (true, true);
                }
            }
            (Ask::Take(to, o), Ok(sheet)) => {
                let c = match to {
                    Some(id) => self.project.channels.iter().position(|c| c.id == id),
                    None => Some(self.project.channels.len()),
                };
                // The channel it was for may be gone by now.
                let Some(c) = c else { return };
                self.edit();
                say(s, format!("{name}: {} cycles", sheet.len()));
                let sheet = Arc::new(sheet);
                if to.is_some() {
                    self.put_sheet(c, o, sheet);
                } else {
                    self.channel = self.project.add_channel(&name, Sound::Wave(sheet));
                    let id = self.project.channels[self.channel].id;
                    self.wave.from = Some(Taken { channel: id, path: job.path, cut: Cut::Auto, failed: false });
                    self.wave.osc = 0;
                }
                self.wave.draw.fresh();
                self.audition();
            }
        }
    }

    pub(super) fn wave_press(&mut self, s: &mut State, t: Wt) {
        match t {
            Wt::Page => {
                self.wave.shown ^= true;
                (self.wave.list, self.wave.draw.open, self.fx.over, self.fx.page) = (false, false, Over::None, 0);
            }
            Wt::Osc(o) => (self.wave.osc, self.fx.page) = (usize::from(o).min(OSCS - 1), 0),
            Wt::Part(n) => (self.wave.part, self.fx.page) = (n, 0),
            Wt::Tables => {
                self.wave.list ^= true;
                self.wave.scroll = 0.0;
            }
            // Picked when the finger lifts, so the list can be dragged along.
            Wt::Table(_) => self.grab = Some(Grab::Level(self.wave.scroll)),
            Wt::Beside(by) => {
                let Some(spec) = self.deep() else { return };
                let own = self.own_sheet().is_some();
                let n = TABLES.len() as i32;
                let mut to = spec.value(knob(self.wave.osc, at::TABLE)) as i32 + i32::from(by);
                if to.rem_euclid(n) as usize == OWN && !own {
                    to += i32::from(by);
                }
                self.pick_table(s, to.rem_euclid(n) as usize);
            }
            Wt::Draw => self.draw_open(s),
            Wt::Import => {
                self.wave.asked ^= true;
                if self.wave.asked {
                    // Docked, the browser is on the screen already.
                    if self.bars.areas[3].w == 0.0 {
                        self.section = BROWSE;
                        self.browse_tab(s, self.browse);
                    }
                    say(s, "Pick a sound in the browser, then Wavetable".into());
                }
            }
            Wt::Take => match self.picked.clone() {
                Some((_, path)) => {
                    self.hush_pick();
                    self.start(s);
                    self.wave_take(&path, Cut::Auto);
                }
                None => say(s, "Pick a sound first".into()),
            },
            Wt::Cut(n) => {
                if let Some(from) = self.wave_from().cloned()
                    && let Some((cut, _)) = Cut::ALL.get(usize::from(n))
                {
                    self.wave_take(&from.path, *cut);
                }
            }
            Wt::Keep => self.keep_table(s),
            Wt::Moved(n) => (self.wave.moved, self.fx.page) = (n, 0),
            Wt::Mover(n) => self.mover(s, usize::from(n).min(MOVERS.len() - 1)),
            Wt::On(t) => self.draw_press(s, t),
        }
    }

    pub(super) fn wave_drag(&mut self, t: Wt, at: (f32, f32)) {
        match (t, self.grab) {
            (Wt::Table(_), Some(Grab::Level(from))) => self.wave.scroll = (from - (at.1 - self.tap.1)).max(0.0),
            (Wt::On(t), _) => self.draw_drag(t, at),
            _ => {}
        }
    }

    pub(super) fn wave_release(&mut self, s: &mut State, t: Wt, still: bool) {
        self.grab = None;
        match t {
            Wt::Table(n) if still => {
                let n = usize::from(n);
                self.wave.list = false;
                // With no table of its own yet, that is one to draw.
                if n == OWN && self.own_sheet().is_none() { self.draw_open(s) } else { self.pick_table(s, n) }
            }
            Wt::On(t) => self.draw_release(s, t, still),
            _ => {}
        }
    }

    pub(super) fn wave_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        let over = self.section == SOUND && self.wave_shown() && self.wave.list && self.wave.room.hit(x, y);
        if over {
            self.wave.scroll = (self.wave.scroll - dy).max(0.0);
        }
        over
    }

    /// The file the open oscillator's table was taken from this session, or the one that would not be cut.
    fn wave_from(&self) -> Option<&Taken> {
        let on = self.deep().is_some_and(|s| s.value(knob(self.wave.osc, at::TABLE)) as usize == OWN);
        let here = self.project.channels.get(self.channel)?.id;
        self.wave.from.as_ref().filter(|f| f.channel == here && (on || f.failed))
    }

    /// Whether the open channel's table is still being read from its file.
    pub(super) fn wave_reading(&self) -> bool {
        self.wave.job.as_ref().is_some_and(|j| j.ask == Ask::Look)
    }

    /// Puts the open oscillator on table `n`, heard at once.
    fn pick_table(&mut self, s: &mut State, n: usize) {
        self.edit();
        let o = self.wave.osc;
        let ch = &mut self.project.channels[self.channel];
        ch.turn(knob(o, at::TABLE), n as f32);
        wake(&mut ch.knobs, o);
        self.start(s);
        self.audition();
    }

    /// Writes the open oscillator's table as a file other synths read too.
    fn keep_table(&mut self, s: &mut State) {
        let Some(spec) = self.deep() else { return };
        let n = spec.value(knob(self.wave.osc, at::TABLE)) as usize;
        let name = if n == OWN { self.project.channels[self.channel].name.clone() } else { TABLES[n].to_owned() };
        let sheet = match self.table_shown(n) {
            Shown::Own(w) => w,
            Shown::Ready(t) => Arc::new(Sheet::from_table(t)),
        };
        let wrote = tables::dir()
            .ok_or("There is nowhere to keep it".to_owned())
            .and_then(|d| tables::write(&sheet, &d, &name));
        say(
            s,
            match wrote {
                Ok(p) => format!("{} is with your files, under Wavetables", stem(&p)),
                Err(e) => e,
            },
        );
    }

    /// The place in the matrix of what the motion part moves.
    fn moved_target(&self) -> usize {
        let osc = target::OSC + self.wave.osc * target::PER_OSC;
        match self.wave.moved {
            0 => osc + target::OSC_POSITION,
            1 => osc + target::OSC_WARP,
            2 => osc + target::OSC_LEVEL,
            3 => osc + target::OSC_DETUNE,
            4 => osc + target::OSC_PITCH,
            _ => target::FILTER + 3 * self.wave_filter(),
        }
    }

    /// The filter the open oscillator goes through first.
    fn wave_filter(&self) -> usize {
        let route = self.deep().map_or(0.0, |s| s.value(knob(self.wave.osc, at::ROUTE)));
        usize::from(route == 1.0).min(FILTERS - 1)
    }

    /// A mover touched: it starts moving what is chosen; touched again, once its knobs are shown, it stops.
    fn mover(&mut self, s: &mut State, n: usize) {
        let Some(spec) = self.deep() else { return };
        let (from, to) = (MOVERS[n].1, self.moved_target());
        let rows = matrix(&spec);
        let here = rows.iter().position(|r| (r.0, r.1) == (from, to));
        let was = std::mem::replace(&mut self.wave.mover, n);
        self.fx.page = 0;
        let (row, set) = match here {
            Some(_) if was != n => return,
            Some(row) => (row, [0.0; 4]),
            None => match rows.iter().position(|r| r.0 == 0 || r.1 == 0) {
                Some(row) => (row, [from as f32, 0.0, to as f32, AMOUNT]),
                None => return say(s, "All twelve rows of the matrix are taken".into()),
            },
        };
        self.edit();
        let ch = &mut self.project.channels[self.channel];
        for (k, v) in set.into_iter().enumerate() {
            ch.turn(at::ROW + row * at::PER_ROW + k, v);
        }
        self.start(s);
        self.audition();
    }

    /// The page in `r`.
    pub(super) fn wave_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(spec) = self.deep() else { return };
        // Come back to without a pick, nothing is waited for any more.
        self.wave.asked &= self.bars.areas[3].w > 0.0;
        let r = Rect::new(r.x + S2, r.y, r.w - 2.0 * S2, r.h - S1);
        if let Over::Places(id) = self.fx.over {
            let names = spec.choices(usize::from(id.index.saturating_sub(CHANNEL_KNOB)));
            return self.place_list(p, s, r, id, names);
        }
        if self.wave.draw.open {
            return self.draw_page(p, s, r);
        }
        let y = self.wave_head(p, s, r, &spec);
        let body = Rect::new(r.x, y, r.w, r.y + r.h - y);
        if self.wave.list {
            return self.table_list(p, s, body, &spec);
        }
        let tint = look::hue(self.channel);
        let part = self.wave.part;
        // The picture beside the knobs on a phone held across, over them where it is tall; what moves a table
        // needs a phone's whole width.
        let low = body.h < 420.0;
        let (pic, side) = if low {
            let w = if part == MOTION { 0.0 } else { (body.w * 0.42).floor() };
            let gap = if w > 0.0 { S3 } else { 0.0 };
            (Rect::new(body.x, body.y, w, body.h), Rect::new(body.x + w + gap, body.y, body.w - w - gap, body.h))
        } else {
            // All the knobs need no more; the rest is the picture's.
            let h = (body.h * 0.46).max(body.h - KNOBS_NEED).floor();
            (Rect::new(body.x, body.y, body.w, h), Rect::new(body.x, body.y + h + S2, body.w, body.h - h - S2))
        };
        if pic.w > 0.0 {
            match part {
                COPIES => copies_picture(p, pic, &spec, self.wave.osc, tint),
                FILTER => self.filter_picture(p, pic, &spec, tint),
                _ => self.table_picture(p, s, pic, &spec, tint),
            }
        }
        let tabs = |p: &mut Painter, s: &mut State, r: Rect, on: u8| {
            let r = Rect::new(r.x, r.y + 4.0, r.w.min(if low && part == MOTION { r.w * 0.42 } else { 480.0 }), 40.0);
            kit::tabs(p, s, r, &PARTS, (on.into(), on.into()), |n| Target::Create(Cr::Wave(Wt::Part(n as u8))));
        };
        tabs(p, s, side, part);
        let board = Rect::new(side.x, side.y + TOUCH + S1, side.w, side.h - TOUCH - S1);
        let items = match part {
            // On a phone what is moved stands on the same line.
            MOTION if low => {
                let x = side.x + side.w * 0.42 + S2;
                let line = Rect::new(x, side.y + 4.0, side.x + side.w - x, 40.0);
                return self.motion(p, s, (line, board), &spec, tint);
            }
            MOTION => {
                let line = Rect::new(board.x, board.y + 4.0, board.w.min(560.0), 40.0);
                let board = Rect::new(board.x, board.y + TOUCH + S1, board.w, board.h - TOUCH - S1);
                return self.motion(p, s, (line, board), &spec, tint);
            }
            COPIES => {
                let k = [at::UNISON, at::DETUNE, at::BLEND, at::WIDTH].map(|k| knob(self.wave.osc, k));
                k.into_iter().chain([at::SCATTER + self.wave.osc]).collect()
            }
            FILTER => {
                let f = at::FILTER + self.wave_filter() * at::PER_FILTER;
                let own = [at::CUTOFF, at::RESONANCE, at::DRIVE, at::SWEEP, at::TRACK, at::MIX].map(|k| f + k);
                [knob(self.wave.osc, at::ROUTE), f].into_iter().chain(own).collect()
            }
            _ => [
                at::WARP,
                at::POSITION,
                at::BEND,
                at::LEVEL,
                at::OCTAVE,
                at::SEMI,
                at::FINE,
                at::PAN,
                at::PHASE,
                at::RANDOM,
            ]
            .map(|k| knob(self.wave.osc, k))
            .to_vec(),
        };
        let items: Vec<Item> = items.into_iter().map(|i: usize| self.wave_item(&spec, i, None)).collect();
        self.board(p, s, board, &items, tint);
    }

    /// Knob `i` for the board, under `name` or its own.
    fn wave_item(&self, spec: &InstrumentSpec, i: usize, name: Option<String>) -> Item {
        let (v, d) = (spec.value(i), spec.descs()[i]);
        Item {
            id: self.wave_id(i),
            name: name.unwrap_or_else(|| short(d.name)).into(),
            text: spec.text(i, v),
            places: spec.choices(i),
            v,
            d,
        }
    }

    /// The oscillators, the open one's table and what can be done with it; where the room under them starts.
    fn wave_head(&mut self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec) -> f32 {
        let t = |w| Target::Create(Cr::Wave(w));
        let y = r.y + 4.0;
        let o = self.wave.osc;
        let tabs = Rect::new(r.x, y, 4.0 * TOUCH + S1, 40.0);
        kit::tabs(p, s, tabs, &["A", "B", "C", "D"], (o, o as f32), |n| t(Wt::Osc(n as u8)));
        // The ones that sound have a light.
        for n in (0..OSCS).filter(|&n| spec.value(knob(n, at::LEVEL)) > 0.0) {
            let x = tabs.x + S1 * 0.5 + (n as f32 + 0.5) * TOUCH;
            p.rect(x + 8.0, y + 9.0, 4.0, 4.0, 2.0, look::hue(self.channel));
        }
        let mut x = tabs.x + tabs.w + S2;
        let tools = [
            (Icon::Pencil, "Draw", false, Wt::Draw),
            (Icon::Files, "Import", self.wave.asked, Wt::Import),
            (Icon::Save, "Save", false, Wt::Keep),
        ];
        let widths = tools.map(|t| kit::tool_width(p, Some(t.0), t.1, false).max(TOUCH));
        let all: f32 = widths.iter().map(|w| w + S1).sum();
        let one = x + 2.0 * TOUCH + 120.0 + S2 + all <= r.x + r.w;
        let table = spec.value(knob(o, at::TABLE)) as usize;
        let right = if one { r.x + r.w - all - S2 } else { r.x + r.w };
        let name = (right - x - 2.0 * TOUCH).clamp(TOUCH, 220.0);
        super::chip(p, s, Rect::new(x, y, TOUCH, 40.0), "<", false, Cr::Wave(Wt::Beside(-1)));
        x += TOUCH;
        super::chip(p, s, Rect::new(x, y, name, 40.0), TABLES[table], self.wave.list, Cr::Wave(Wt::Tables));
        x += name;
        super::chip(p, s, Rect::new(x, y, TOUCH, 40.0), ">", false, Cr::Wave(Wt::Beside(1)));
        let (mut x, y) = if one { (r.x + r.w - all, y) } else { (r.x, y + TOUCH) };
        for ((mark, label, on, w), width) in tools.into_iter().zip(widths) {
            let look = if on { kit::Look::On(SUGAR) } else { kit::Look::Quiet };
            kit::tool(p, s, Rect::new(x, y, width, 40.0), (Some(mark), label), look, t(w));
            x += width + S1;
        }
        y + TOUCH
    }

    /// Every table as a tile with its first, middle and last cycles; over them, ways to cut the file an own one
    /// came from.
    fn table_list(&mut self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec) {
        let mut top = r.y;
        if let Some(from) = self.wave_from().cloned() {
            let all = Cut::ALL.iter().zip(0u8..);
            let chips =
                all.map(|((c, name), i)| (*name, *c == from.cut && !from.failed, Target::Create(Cr::Wave(Wt::Cut(i)))));
            let line = Rect::new(r.x, r.y, r.w, 0.0);
            top = kit::choices(p, s, (line, r), "The file cut every so many frames", TOUCH, chips) - S1;
        }
        let r = Rect::new(r.x, top, r.w, r.y + r.h - top);
        self.wave.room = r;
        // Larger where there is room for them all.
        let tall = r.h > 500.0;
        let cols = (r.w / if tall { TILE.0 * 1.5 } else { TILE.0 }).floor().max(2.0);
        let high = if tall { TILE.1 * 2.0 } else { TILE.1 };
        let (w, line) = (r.w / cols, high + S1);
        // The channel's own first.
        let order: Vec<usize> = std::iter::once(OWN).chain((0..TABLES.len()).filter(|n| *n != OWN)).collect();
        let rows = (order.len() as f32 / cols).ceil();
        // Whole rows, so none is cut at the edge.
        let fit = ((r.h + S1) / line).floor().max(1.0);
        self.wave.scroll = self.wave.scroll.min((rows - fit).max(0.0) * line);
        let first = (self.wave.scroll / line).round();
        let on = spec.value(knob(self.wave.osc, at::TABLE)) as usize;
        let tint = look::hue(self.channel);
        for (k, &n) in order.iter().enumerate() {
            let row = (k as f32 / cols).floor() - first;
            if row < 0.0 || row >= fit {
                continue;
            }
            let b = Rect::new(r.x + (k as f32 % cols) * w, r.y + row * line, w - S1, high);
            let t = Target::Create(Cr::Wave(Wt::Table(n as u8)));
            let (d, ink) = kit::face(p, s, b, if n == on { kit::Look::On(SUGAR) } else { kit::Look::Plain }, t);
            hit(s, b, t);
            let bare = n == OWN && self.own_sheet().is_none();
            let name = if bare { "Draw your own" } else { TABLES[n] };
            p.text_in(d.x + S2, d.y + d.h - 8.0, d.w - S3, Style { colour: ink, ..kit::CAPTION }, name);
            let g = Rect::new(d.x + S2, d.y + 6.0, d.w - 2.0 * S2, d.h - 28.0);
            if bare {
                kit::icon(p, (g.x + g.w * 0.5, g.y + g.h * 0.5), 10.0, Icon::Pencil, kit::TEXT2);
                continue;
            }
            let shown = self.table_shown(n);
            for (at, part) in [0.0, 0.5, 1.0].into_iter().enumerate() {
                let g = Rect::new(g.x + at as f32 * (g.w + S1) / 3.0, g.y, (g.w - 2.0 * S1) / 3.0, g.h);
                let y = |k: usize| g.y + g.h * 0.5 * (1.0 - shown.between(part, k as f32 / TILE_POINTS as f32) * 0.95);
                trace(p, g, TILE_POINTS, y, look::mix(kit::INK3, tint, 0.9), 0.0, 0);
            }
        }
        if rows > fit {
            let (h, x) = (fit * line - S1, r.x + r.w + 2.0);
            p.rect(x, r.y, 3.0, h, 1.5, kit::INK0);
            p.rect(x, r.y + h * first / rows, 3.0, h * fit / rows, 1.5, kit::TEXT3);
        }
    }

    /// The table's cycles one behind the other, the first in front, with the one read now lit and how far what
    /// moves it reaches. Dragged, it turns the position as its knob does.
    fn table_picture(&self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec, tint: u32) {
        kit::well(p, r);
        let o = self.wave.osc;
        hit(s, r, Target::Create(Cr::Turn(self.wave_id(knob(o, at::POSITION)))));
        let table = spec.value(knob(o, at::TABLE)) as usize;
        if table == OWN && self.wave_reading() {
            return kit::centred(p, r, SMALL, "Reading its cycles...");
        }
        let shown = self.table_shown(table);
        let at = spec.value(knob(o, at::POSITION));
        let g = Rect::new(r.x + S3, r.y + S3, r.w - 2.0 * S3 - 20.0, r.h - 2.0 * S3 - 14.0);
        // Back and to the right by a share of the room; one cycle alone stands in the middle.
        let n = shown.frames();
        let deep = if n > 1 { 1.0 } else { 0.0 };
        let (over, up) = (g.w * 0.22 * deep, g.h * 0.52 * deep);
        let (w, half) = (g.w - over, (g.h - up) * 0.46);
        let line = |p: &mut Painter, t: f32, ink: u32, thick: f32| {
            let (x, mid) = (g.x + over * t, g.y + g.h - half * 1.08 - up * t);
            let points = if thick > 1.5 { POINTS * 2 } else { POINTS };
            let point = |k: usize| {
                let u = k as f32 / points as f32;
                (x + w * u, mid - half * shown.between(t, u))
            };
            let mut a = point(0);
            for k in 1..=points {
                let b = point(k);
                p.line(a, b, thick, ink);
                a = b;
            }
        };
        let many = n.min(BEHIND);
        for k in (0..many).rev().filter(|_| n > 1) {
            let t = k as f32 / (many - 1) as f32;
            let near = 1.0 - ((t - at).abs() * 3.0).min(1.0);
            line(p, t, look::mix(kit::INK2, tint, 0.22 + 0.4 * near), 1.0);
        }
        line(p, at, look::mix(tint, look::HEAD, 0.5), 2.0);
        // Where it stands on a rail, with how far it is moved.
        let (x, h) = (r.x + r.w - S3 - 4.0, r.h - 2.0 * S3 - 14.0);
        let y = |t: f32| g.y + h * (1.0 - t.clamp(0.0, 1.0));
        p.rect(x, g.y, 4.0, h, 2.0, kit::INK3);
        if let Some((low, high)) = reach(spec, target::OSC + o * target::PER_OSC + target::OSC_POSITION) {
            let (a, b) = (y(at + high), y(at + low));
            p.rect(x, a, 4.0, (b - a).max(2.0), 2.0, kit::AUTO);
        }
        p.rect(x - 4.0, y(at) - 2.0, 12.0, 4.0, 2.0, look::HEAD);
        let words =
            if n == 1 { "One cycle".to_owned() } else { format!("{n} cycles, at {:.0}", 1.0 + at * (n - 1) as f32) };
        p.text(g.x, r.y + r.h - 8.0, kit::CAPTION, &words);
    }

    /// How loud the filter lets each tone through.
    fn filter_picture(&mut self, p: &mut Painter, r: Rect, spec: &InstrumentSpec, tint: u32) {
        kit::well(p, r);
        let f = at::FILTER + self.wave_filter() * at::PER_FILTER;
        let v = |k: usize| spec.value(f + k);
        if spec.value(knob(self.wave.osc, at::ROUTE)) == 3.0 {
            return kit::centred(p, r, SMALL, "Goes past the filters: Route sends it through one");
        }
        let g = Rect::new(r.x + S3, r.y + S2, r.w - 2.0 * S3, r.h - S2 - 18.0);
        let n = (g.w / 3.0).clamp(24.0, 240.0) as usize;
        let hz = |u: f32| 20.0 * 1000f32.powf(u);
        let key = [v(0), v(at::CUTOFF), v(at::RESONANCE), v(at::DRIVE), v(at::MIX), v(at::DRIVE_SHAPE), n as f32];
        if self.wave.curve.as_ref().is_none_or(|c| c.0 != key) {
            let knobs = Knobs {
                kind: key[0] as u8,
                hz: djsugar_studio::dsp::key_to_hz(key[1]),
                res: key[2],
                drive: key[3],
                mix: key[4],
                shape: key[5] as u8,
            };
            let at: Vec<f32> = (0..=n).map(|k| hz(k as f32 / n as f32)).collect();
            self.wave.curve = Some((key, response(&knobs, &at, 48_000.0)));
        }
        let Some((_, curve)) = &self.wave.curve else { return };
        let y = |db: f32| g.y + g.h * ((18.0 - db) / 66.0).clamp(0.0, 1.0);
        p.rect(g.x, y(0.0), g.w, 1.0, 0.0, kit::LINE);
        for (f, name) in [(100.0, "100"), (1000.0, "1k"), (10_000.0, "10k")] {
            let x = g.x + g.w * (f / 20.0f32).log10() / 3.0;
            p.rect(x, g.y, 1.0, g.h, 0.0, kit::LINE_SOFT);
            p.text(x + 3.0, r.y + r.h - 7.0, TINY, name);
        }
        trace(p, g, n, |k| y(curve[k]), tint, g.y + g.h, look::mix(kit::INK0, tint, 0.16));
    }

    /// What moves the open oscillator: what is moved, by which of the synth's sources, and how much and how.
    fn motion(&mut self, p: &mut Painter, s: &mut State, (line, r): (Rect, Rect), spec: &InstrumentSpec, tint: u32) {
        let moved = usize::from(self.wave.moved);
        kit::tabs(p, s, line, &MOVED, (moved, moved as f32), |n| Target::Create(Cr::Wave(Wt::Moved(n as u8))));
        let to = self.moved_target();
        let rows = matrix(spec);
        let row_of = |from: usize| rows.iter().position(|r| (r.0, r.1) == (from, to));
        // As many across as leave each a finger wide.
        let cols = ((r.w / (TOUCH + 14.0)).floor() as usize).clamp(1, MOVERS.len());
        let w = (r.w / cols as f32).min(110.0);
        let y = r.y + 4.0;
        for (n, (name, from)) in MOVERS.iter().enumerate() {
            let b = Rect::new(r.x + (n % cols) as f32 * w, y + (n / cols) as f32 * TOUCH, w - S1, 40.0);
            let look = match row_of(*from) {
                Some(_) if n == self.wave.mover => kit::Look::On(kit::AUTO),
                Some(_) => kit::Look::On(tint),
                None => kit::Look::Plain,
            };
            kit::button(p, s, b, name, look, Target::Create(Cr::Wave(Wt::Mover(n as u8))));
        }
        let y = y + MOVERS.len().div_ceil(cols) as f32 * TOUCH;
        let board = Rect::new(r.x, y, r.w, r.y + r.h - y);
        let (_, chosen) = MOVERS[self.wave.mover];
        // How much each moves it, the chosen one's first; beside them the chosen one's own knobs.
        let mut on: Vec<(&str, usize)> = MOVERS.iter().filter_map(|m| Some((m.0, row_of(m.1)?))).collect();
        on.sort_by_key(|m| m.0 != MOVERS[self.wave.mover].0);
        if on.is_empty() {
            let hint = format!("Tap what is to move its {}", MOVED[moved].to_lowercase());
            return kit::centred(p, Rect::new(board.x, board.y, board.w, board.h.min(60.0)), SMALL, &hint);
        }
        let cell = if board.w * 0.38 >= 2.0 * 84.0 { 84.0 } else { TOUCH + S2 };
        let fit = ((board.w * 0.38 / cell) as usize).max(1);
        for (n, (name, row)) in on.iter().take(fit).enumerate() {
            let i = at::ROW + row * at::PER_ROW + at::AMOUNT;
            let (id, text) = (self.wave_id(i), spec.text(i, spec.value(i)));
            let b = Rect::new(board.x + n as f32 * cell, board.y, cell - S1, board.h.min(116.0));
            let at = self.project.learned(id).unwrap_or_default();
            dial(p, s, b, board, &Dial { name, text: &text, at, tint: kit::AUTO, centred: true }, id);
        }
        let w = on.len().min(fit) as f32 * cell + S2;
        let board = Rect::new(board.x + w, board.y, board.w - w, board.h);
        let mut items: Vec<Item> = Vec::new();
        if row_of(chosen).is_some() {
            let own: Vec<usize> = match chosen {
                n if (source::LFO..source::LFO + LFOS).contains(&n) => {
                    let l = at::LFO + (n - source::LFO) * at::PER_LFO;
                    // In step with the song its rate has nothing to say.
                    let free = spec.value(l + at::BEATS) == 0.0;
                    let k = [at::SHAPE, at::BEATS, if free { at::RATE } else { at::TURN }, at::RISE];
                    k.map(|k| l + k).to_vec()
                }
                n if (source::ENV..source::ENV + ENVS).contains(&n) => {
                    let e = at::ENV + (n - source::ENV) * at::PER_ENV;
                    [at::ATTACK, at::HOLD, at::DECAY, at::SUSTAIN, at::RELEASE].map(|k| e + k).to_vec()
                }
                n if (source::MACRO..source::DRIFT).contains(&n) => vec![at::MACRO + n - source::MACRO],
                _ => Vec::new(),
            };
            items.extend(own.into_iter().map(|i| self.wave_item(spec, i, None)));
        }
        // On a phone there is one row for them: the stepped ones before the dials rather than over them.
        let (steps, dials): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|x| x.places.is_some());
        if board.h < 160.0 && !steps.is_empty() {
            let w = (board.w * 0.56).floor();
            self.board(p, s, Rect::new(board.x, board.y, w, board.h), &steps, tint);
            let rest = Rect::new(board.x + w + S2, board.y, board.w - w - S2, board.h);
            return self.board(p, s, rest, &dials, tint);
        }
        let items: Vec<Item> = steps.into_iter().chain(dials).collect();
        self.board(p, s, board, &items, tint);
    }
}

/// An oscillator put to use that made no sound of its own is turned up.
fn wake(knobs: &mut [f32], o: usize) {
    if let Some(level) = knobs.get_mut(knob(o, at::LEVEL)).filter(|l| **l == 0.0) {
        *level = 0.6;
    }
}

/// The matrix's rows: what moves, what is moved and how much.
fn matrix(spec: &InstrumentSpec) -> [(usize, usize, f32); ROWS] {
    std::array::from_fn(|r| {
        let v = |k: usize| spec.value(at::ROW + r * at::PER_ROW + k);
        (v(at::SOURCE) as usize, v(at::TARGET) as usize, v(at::AMOUNT))
    })
}

/// How far down and up `to` is moved by the matrix; none when nothing moves it.
fn reach(spec: &InstrumentSpec, to: usize) -> Option<(f32, f32)> {
    let rows = matrix(spec);
    let mut on = rows.iter().filter(|r| r.0 != 0 && r.1 == to && r.2 != 0.0).peekable();
    on.peek()?;
    Some(on.fold((0.0, 0.0), |(low, high), &(from, _, a)| {
        if swings(from) { (low - a.abs(), high + a.abs()) } else { (low + a.min(0.0), high + a.max(0.0)) }
    }))
}

/// The copies stacked on a note: across by how far each is out of tune, up to the left side or down to the right.
fn copies_picture(p: &mut Painter, r: Rect, spec: &InstrumentSpec, o: usize, tint: u32) {
    kit::well(p, r);
    let v = |k: usize| spec.value(knob(o, k));
    let stack = Stack::new(v(at::UNISON) as usize, v(at::BLEND), v(at::WIDTH));
    let g = Rect::new(r.x + S3 + 10.0, r.y + S3, r.w - 2.0 * S3 - 20.0, r.h - 2.0 * S3 - 12.0);
    let (cx, cy) = (g.x + g.w * 0.5, g.y + g.h * 0.5);
    p.rect(g.x, cy, g.w, 1.0, 0.0, kit::LINE);
    p.rect(cx, g.y, 1.0, g.h, 0.0, kit::LINE);
    for (name, y) in [("L", g.y + 8.0), ("R", g.y + g.h)] {
        p.text(cx + 5.0, y, TINY, name);
    }
    let scatter = spec.value(at::SCATTER + o);
    let top = stack.copies().fold(0.01f32, |m, (_, g)| m.max(g[0]).max(g[1]));
    for (place, [left, right]) in stack.copies() {
        let lean = (left - right) / (left + right).max(1e-3);
        let (x, y) = (cx + place * v(at::DETUNE) / 100.0 * g.w * 0.5, cy - lean * (g.h * 0.5 - 8.0));
        let size = 4.0 + 5.0 * left.max(right) / top;
        // Those that read further on in the table are lighter.
        let ink = look::mix(tint, look::HEAD, 0.5 * scatter * (place + 1.0) * 0.5);
        p.rect(x - 0.5, y.min(cy), 1.0, (y - cy).abs(), 0.0, fade(tint, 0x60));
        p.rect(x - size, y - size, size * 2.0, size * 2.0, size, ink);
    }
    let words = match stack.count {
        1 => "One voice a note".to_owned(),
        n => format!("{n} copies, {:.0} cents apart at most", v(at::DETUNE) * 2.0),
    };
    p.text(r.x + S3, r.y + r.h - 8.0, kit::CAPTION, &words);
}

#[cfg(test)]
mod tests {
    use super::super::tests::{paint_at, tap};
    use super::super::wave_draw::Dr;
    use super::*;
    use crate::state::{Key, Mods, View};

    const SIZES: [(f32, f32); 4] = [(772.0, 360.0), (890.0, 411.0), (1100.0, 700.0), (1920.0, 1080.0)];

    fn open() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SOUND;
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Studio(InstrumentSpec::new(Kind::Deep { table: None })));
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Wave(Wt::Page));
        paint_at(&mut s, 890.0, 411.0);
        s
    }

    fn value(s: &State, i: usize) -> f32 {
        s.create.deep().unwrap().value(i)
    }

    fn go(s: &mut State, t: Wt) {
        paint_at(s, 890.0, 411.0);
        tap(s, Cr::Wave(t));
        paint_at(s, 890.0, 411.0);
    }

    #[test]
    fn the_page_is_offered_for_the_deep_synth_alone() {
        let mut s = open();
        assert!(s.create.wave_shown());
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Bass808);
        paint_at(&mut s, 890.0, 411.0);
        assert!(!s.create.wave_shown() && s.rect_of(Target::Create(Cr::Wave(Wt::Page))).is_none());
    }

    #[test]
    fn the_browsers_wavetable_synth_and_the_wavetable_presets_open_on_it() {
        let mut s = open();
        super::super::tests::add_sound(&mut s, "Wavetable synth");
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.wave_shown());
        assert_eq!(TABLES[value(&s, knob(0, at::TABLE)) as usize], "Formant");
        assert!(reach(&s.create.deep().unwrap(), target::OSC + target::OSC_POSITION).is_some(), "and it moves");
        let presets = &djsugar_studio::instrument::presets::PRESETS;
        let n = presets.iter().position(|p| p.name == "Many mouths").unwrap();
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Preset(n as u16));
        paint_at(&mut s, 890.0, 411.0);
        assert_eq!(TABLES[value(&s, knob(0, at::TABLE)) as usize], "Choir");
        // Drawn on, the preset's other knobs stay.
        s.with_create(|c, s| c.draw_open(s));
        assert_eq!((value(&s, at::SCATTER), value(&s, knob(0, at::TABLE))), (0.5, OWN as f32));
    }

    #[test]
    fn everything_on_every_part_can_be_touched_apart_from_the_rest() {
        for (w, h) in SIZES {
            for (part, moved) in [(0, 0), (COPIES, 0), (FILTER, 0), (MOTION, 0), (MOTION, 5)] {
                for (list, draw) in [(false, false), (true, false), (false, true)] {
                    let mut s = open();
                    // With a mover on, its knobs stand there too.
                    s.with_create(|c, s| c.mover(s, 0));
                    (s.create.wave.part, s.create.wave.moved, s.create.wave.list) = (part, moved, list);
                    if draw {
                        s.with_create(|c, s| c.draw_open(s));
                    }
                    paint_at(&mut s, w, h);
                    let ours = |t: &Target| matches!(t, Target::Create(Cr::Wave(_) | Cr::Turn(_)));
                    let all: Vec<_> = s.hits.iter().filter(|x| ours(&x.target)).collect();
                    assert!(all.len() > 6, "{part} at {w}");
                    for (i, a) in all.iter().enumerate() {
                        let r = a.rect;
                        assert!(r.w >= TOUCH - 0.5 && r.h >= 36.0, "{:?} at {w}: {r:?}", a.target);
                        assert!(
                            r.x >= -0.5 && r.x + r.w <= w + 0.5 && r.y + r.h <= h + 0.5,
                            "{:?} at {w}: {r:?}",
                            a.target
                        );
                        for b in &all[i + 1..] {
                            let q = b.rect;
                            let over = (r.x + r.w).min(q.x + q.w) - r.x.max(q.x);
                            let down = (r.y + r.h).min(q.y + q.h) - r.y.max(q.y);
                            assert!(
                                over < 1.0 || down < 1.0,
                                "{:?} covers {:?} at {w}: {r:?} {q:?}",
                                a.target,
                                b.target
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_table_is_picked_from_the_list_or_stepped_to_and_wakes_a_silent_oscillator() {
        let mut s = open();
        go(&mut s, Wt::Osc(1));
        assert_eq!(value(&s, knob(1, at::LEVEL)), 0.0);
        go(&mut s, Wt::Tables);
        go(&mut s, Wt::Table(3));
        assert!(!s.create.wave.list, "picked, the list goes");
        assert_eq!((value(&s, knob(1, at::TABLE)), value(&s, knob(0, at::TABLE))), (3.0, 0.0));
        assert!(value(&s, knob(1, at::LEVEL)) > 0.3);
        go(&mut s, Wt::Beside(1));
        assert_eq!(value(&s, knob(1, at::TABLE)), 4.0);
        s.with_create(|c, s| c.pick_table(s, OWN - 1));
        go(&mut s, Wt::Beside(1));
        assert_eq!(value(&s, knob(1, at::TABLE)), (OWN + 1) as f32, "past an own one that is not there");
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(value(&s, knob(1, at::TABLE)), (OWN - 1) as f32);
        // Every table is reached by dragging the list.
        go(&mut s, Wt::Tables);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..TABLES.len() {
            paint_at(&mut s, 772.0, 360.0);
            seen.extend(s.hits.iter().filter_map(|x| match x.target {
                Target::Create(Cr::Wave(Wt::Table(n))) => Some(n),
                _ => None,
            }));
            let t = s.hits.iter().find(|x| matches!(x.target, Target::Create(Cr::Wave(Wt::Table(_))))).unwrap().target;
            let Target::Create(t) = t else { panic!() };
            s.create_press(t, (300.0, 250.0));
            s.create_drag(t, 300.0, 186.0);
            s.create_release(t, (300.0, 186.0));
        }
        assert_eq!(seen.len(), TABLES.len());
    }

    #[test]
    fn a_mover_moves_what_is_chosen_until_it_is_touched_again() {
        let mut s = open();
        go(&mut s, Wt::Part(MOTION));
        go(&mut s, Wt::Mover(0));
        let rows = |s: &State| matrix(&s.create.deep().unwrap());
        let position = target::OSC + target::OSC_POSITION;
        assert_eq!(rows(&s)[0], (source::LFO, position, AMOUNT));
        assert_eq!(reach(&s.create.deep().unwrap(), position), Some((-AMOUNT, AMOUNT)), "an LFO goes both ways");
        go(&mut s, Wt::Mover(5));
        assert_eq!(reach(&s.create.deep().unwrap(), position), Some((-AMOUNT, 2.0 * AMOUNT)), "velocity one");
        go(&mut s, Wt::Mover(0));
        assert_eq!(rows(&s)[0].0, source::LFO, "shown first");
        go(&mut s, Wt::Mover(0));
        assert_eq!((rows(&s)[0], rows(&s)[1].0), ((0, 0, 0.0), source::VELOCITY), "then taken off");
        go(&mut s, Wt::Moved(5));
        go(&mut s, Wt::Mover(4));
        assert_eq!(rows(&s)[0].1, target::FILTER, "in the row left free");
        for n in 0..MOVERS.len() as u8 {
            for m in 0..2 {
                s.create.wave.moved = m;
                s.with_create(|c, s| c.mover(s, n.into()));
            }
        }
        assert!(rows(&s).iter().all(|r| r.0 != 0) && s.toast.is_some(), "full, it says so");
    }

    fn wait(s: &mut State) {
        let from = std::time::Instant::now();
        while s.create.wave.busy() && from.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            paint_at(s, 890.0, 411.0);
        }
        assert!(!s.create.wave.busy());
    }

    #[test]
    fn a_sound_file_is_taken_as_the_table_and_cut_another_way() {
        let dir = std::env::temp_dir().join(format!("create-wave-{}", std::process::id()));
        let mut sheet = Sheet::default();
        sheet.duplicate(0);
        let file = tables::write(&sheet, &dir, "Two sines").unwrap();
        let mut s = open();
        s.with_create(|c, _| c.project.channels[c.channel].turn(at::DIRT, 0.4));
        go(&mut s, Wt::Import);
        assert!(s.create.wave.asked && s.create.section == BROWSE, "to the browser for one");
        s.create.picked = Some(("Two sines".into(), file.clone()));
        s.with_create(|c, s| c.wave_press(s, Wt::Take));
        wait(&mut s);
        let len = |s: &State| s.create.own_sheet().unwrap().len();
        assert_eq!((len(&s), s.create.section, s.create.wave.asked), (2, SOUND, false));
        assert_eq!(
            (value(&s, knob(0, at::TABLE)), value(&s, at::DIRT)),
            (OWN as f32, 0.4),
            "the rest is left as it was"
        );
        go(&mut s, Wt::Tables);
        go(&mut s, Wt::Cut(4));
        wait(&mut s);
        assert_eq!(len(&s), 4, "every 1024");
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(len(&s), 2);
        // One that cannot be cut so leaves the table as it is and offers the other ways.
        let hiss = dir.join("short.wav");
        std::fs::write(&hiss, crate::sounds::wav(1, 44_100, &[0.5; 1500])).unwrap();
        s.with_create(|c, _| c.wave_take(&hiss, Cut::Auto));
        wait(&mut s);
        assert!(len(&s) == 2 && s.create.wave.list && s.toast.is_some());
        go(&mut s, Wt::Cut(2));
        wait(&mut s);
        assert_eq!(len(&s), 5, "every 256");
        s.create_press(Cr::Undo, (0.0, 0.0));
        // Another oscillator on a ready-made table has nothing to cut again.
        s.with_create(|c, s| (c.wave.osc = 1, c.pick_table(s, 3)));
        assert!(s.create.wave_from().is_none());
        s.create.wave.osc = 0;
        // Onto a channel that is no deep synth, it is a channel of its own.
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Bass808);
        s.with_create(|c, _| c.wave_take(&file, Cut::Auto));
        wait(&mut s);
        assert_eq!((s.create.channel, len(&s)), (s.create.project.channels.len() - 1, 2));
        assert_eq!(s.create.project.channels[c].sound, Sound::Bass808);
        // One read from its file is drawn once it is read.
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Table(file));
        paint_at(&mut s, 890.0, 411.0);
        wait(&mut s);
        assert_eq!(len(&s), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn escape_goes_back_a_step_at_a_time() {
        let mut s = open();
        go(&mut s, Wt::Draw);
        go(&mut s, Wt::On(Dr::Tools));
        let back = |s: &mut State| s.create_key(Key::Escape, Mods::default());
        assert!(back(&mut s) && s.create.wave.draw.open, "the tools first");
        assert!(back(&mut s) && !s.create.wave.draw.open && s.create.wave_shown());
        assert!(back(&mut s) && !s.create.wave_shown());
        go(&mut s, Wt::Page);
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Fx(super::super::fxui::Fx::Knobs));
        assert!(s.create.knobs_shown() && !s.create.wave_shown(), "straight to the knobs");
    }

    /// Every part, the list and the drawing page as pictures, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn wave_shots() {
        use super::super::tests::shot;
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (tag, size) in [("phone", (2316, 1080, 2.6)), ("desktop", (1920, 1080, 1.0))] {
            let mut s = open();
            let c = s.create.channel;
            for (i, v) in [
                (knob(0, at::TABLE), 7.0),
                (knob(0, at::POSITION), 0.4),
                (knob(0, at::UNISON), 7.0),
                (knob(0, at::DETUNE), 22.0),
                (at::SCATTER, 0.6),
                (at::FILTER + at::CUTOFF, 84.0),
                (at::FILTER + at::RESONANCE, 0.6),
            ] {
                s.create.project.channels[c].turn(i, v);
            }
            s.with_create(|c, s| c.mover(s, 0));
            let take = |s: &mut State, name: &str| shot(s, size, &format!("{dir}/{tag}-{name}.ppm"));
            for (n, part) in PARTS.iter().enumerate() {
                s.create.wave.part = n as u8;
                take(&mut s, &part.to_lowercase());
            }
            s.create.wave.list = true;
            take(&mut s, "list");
            s.create.wave.list = false;
            for t in [Wt::Draw, Wt::On(Dr::Canvas)] {
                s.with_create(|c, s| c.wave_press(s, t));
            }
            s.create.wave.draw.fresh();
            take(&mut s, "draw");
            for t in [Dr::As(1), Dr::Tools] {
                s.with_create(|c, s| c.wave_press(s, Wt::On(t)));
            }
            take(&mut s, "bars");
        }
    }

    #[test]
    fn a_names_part_is_left_out_where_the_page_says_it() {
        assert_eq!(short("A warp amount"), "Warp by");
        assert_eq!(short("B position"), "Position");
        assert_eq!(short("Filter 2 envelope 2"), "Envelope 2");
        assert_eq!(short("LFO 1 rate"), "Rate");
        assert_eq!(short("Macro 1"), "Macro 1");
    }
}
