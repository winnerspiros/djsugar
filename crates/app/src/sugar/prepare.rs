//! The Prepare view: each song's map read at a glance, and sets built from the library with the chemistry of
//! every join in sight. Everything it shows is worked out when the sets, the pick or the maps change, and kept.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use djsugar_engine::key::Key as MusicKey;
use djsugar_engine::phrases::PhraseKind;
use djsugar_engine::songmap::{Delivery, SongMap, VoiceFrom};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{fade, hit};
use crate::prepare::set::{self, Flag, Pick, Song, Totals};
use crate::prepare::{Chem, Join, Sets, Style as Way, Traits, chem, map};
use crate::state::{Key, Mods, State, Target, View};
use crate::theme;

const TEXT: u32 = theme::TEXT;
const DIM: u32 = theme::DIM;
const ACCENT: u32 = theme::ACCENT;
const AMBER: u32 = rgb(0xffd54f);
const HEAD: Style = Style::new(15.0, Weight::Semibold, TEXT);
const BODY: Style = Style::new(13.0, Weight::Regular, TEXT);
const SOFT: Style = Style::new(12.0, Weight::Regular, DIM);
const LABEL: Style = Style::new(9.0, Weight::Bold, DIM);
/// A chip's words: as large as body text where the chip has the room, else [`LABEL`].
const CHIP: Style = Style::new(12.0, Weight::Bold, DIM);
const BIG: Style = Style::new(20.0, Weight::Bold, TEXT);

/// The sections the control at the top switches between; another is added by adding its name here.
const SECTIONS: [&str; 4] = ["Library", "Sets", "Mixes", "Inbox"];
const SONGS: u8 = 0;
const SETS: u8 = 1;
/// Mashups and ready mixes: `mixes.rs`.
const MIX: u8 = 2;
/// What each song still needs, and the jobs: `inbox.rs`.
const INBOX: u8 = 3;

mod browse;
mod clipwave;
mod home;
mod inbox;
mod lane;
mod look;
mod lyric;
mod make;
mod mixes;
mod sets;
mod track;
pub use browse::{Bx, Finder};
pub use inbox::Ib;
pub use lane::Ln;
pub use make::Mk;
pub use mixes::Mx;
pub use track::Tk;
/// Wider than this, every pane has a column of its own.
const WIDE: f32 = 1100.0;
/// How long a song added, moved or a list of suggestions changed takes to settle in.
const SETTLE: Duration = Duration::from_millis(220);
/// Built again at each map read, the pool and all that rests on it cost the screen 25 ms every half second.
const POOL_EVERY: Duration = Duration::from_secs(3);
/// How many suggestions a gap offers.
const OFFER: usize = 12;
/// Points of the singing line in a row's miniature.
const VOICE_POINTS: usize = 16;

/// What a press in Prepare touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prep {
    Section(u8),
    /// A row of the songs list, by its place in the library.
    Row(usize),
    List,
    /// A section of the open map, by its place in the map.
    Part(u16),
    MapNow,
    /// The open song's kept map thrown away and made again.
    MapAgain,
    AddPicked,
    CloseSheet,
    Sheet,
    OpenSet(usize),
    NewSet,
    Duplicate,
    Delete,
    Export,
    Import,
    Sets,
    Journey,
    /// A song of the open set.
    Item(usize),
    Pin(usize),
    Remove(usize),
    /// The place between two songs, for suggestions.
    Gap(usize),
    /// The join after a song, to plan it.
    Join(usize),
    /// A suggestion offered, by its place in the list.
    Offer(usize),
    Undo,
    Redo,
    Order,
    Fill,
    Bridge,
    Play,
    Way(u8),
    Bars(i8),
    Exit(u16),
    Entry(u16),
    /// A shape for the energy curve, by its place among the presets.
    Shape(u8),
    /// The grip of a song of the set: a drag here moves it.
    Handle(usize),
    /// The set's chart: opens the curve to draw.
    Curve,
    /// The curve's drawing area.
    Draw,
    PlanAll,
    /// The wished length, in steps of a quarter hour.
    Minutes(i8),
    /// The check before export, and the export past it.
    Check,
    ExportNow,
    /// A weak join's FIX: its suggestions, with what is wrong.
    Fix(usize),
    /// A tab of the sheet, by its panel.
    Front(u8),
    /// The mix section's own.
    Mix(Mx),
    /// The songs browser's own.
    Find(Bx),
    /// The Inbox's and the jobs sheet's own.
    Inbox(Ib),
    /// The track editor's own.
    Track(Tk),
    /// The home screen: its button in the head, a part's card, the hint read, a recent set opened.
    Home,
    Card(u8),
    Hint,
    Recent(usize),
    /// A song played lately, by its place in the library: opened in the songs list.
    Played(usize),
    /// One of the songs offered to play next after the song picked, or at the set's end.
    Next(usize),
    /// The set and playlist maker's own.
    Make(Mk),
    /// The track editor opened from the home on the song picked, else the first in the library.
    EditTrack,
    /// The set's timeline's own.
    Lane(Ln),
}

/// A song's miniature: its sections and singing as shares of its length, worked out once per map.
#[derive(Debug, Default)]
pub struct Mini {
    parts: Vec<(f32, f32, PhraseKind, u8, u8)>,
    voice: [u8; VOICE_POINTS],
}

impl Mini {
    fn of(m: &SongMap) -> Mini {
        let n = m.bars.len().max(1) as f32;
        let parts = m
            .sections
            .iter()
            .map(|s| (s.bar as f32 / n, (s.bar + s.bars) as f32 / n, s.kind, s.sure, s.group))
            .collect();
        let mut voice = [0u8; VOICE_POINTS];
        for (k, v) in voice.iter_mut().enumerate() {
            let (a, b) = (k * m.bars.len() / VOICE_POINTS, ((k + 1) * m.bars.len() / VOICE_POINTS).max(1));
            let bars = &m.bars[a.min(m.bars.len())..b.min(m.bars.len())];
            *v = (bars.iter().map(|b| u32::from(b.vocal)).sum::<u32>() / bars.len().max(1) as u32) as u8;
        }
        Mini { parts, voice }
    }
}

/// What the open set shows, worked out when it or the maps change.
#[derive(Debug, Default)]
struct Worked {
    /// The pool's song for each of the set's songs.
    at: Vec<Option<usize>>,
    /// The chemistry of each join, with the plan the DJ chose over the one found.
    joins: Vec<Option<Chem>>,
    flags: Vec<Flag>,
    totals: Totals,
    /// The singing of each song, 0 to 100.
    sung: Vec<u8>,
}

/// Prepare's own state, one field of `State`.
#[derive(Debug, Default)]
pub struct Prepare {
    section: u8,
    loaded: bool,
    pub sets: Sets,
    open: usize,
    /// The library's mapped songs, offered to the set functions.
    pool: Vec<Pick>,
    pool_at: (usize, usize, usize),
    /// Each pooled song's place in the pool, by its file: what the head counts and each row asks.
    pooled: HashMap<String, usize>,
    pool_tries: u8,
    /// When the pool was last built: while maps still come it is built again at most every [`POOL_EVERY`].
    pooled_when: Option<Instant>,
    /// The library rows the search, the chips and the sort let through, in order.
    rows: Vec<usize>,
    /// The songs browser: search, chips, marks, shortlist.
    pub(crate) find: Finder,
    /// Rows whose song is mapped, and rows: the head's count, read from the rows listed so the two agree.
    mapped: (usize, usize),
    /// The chemistry of each row with the song picked or last in the set.
    fit: Vec<Option<f32>>,
    fit_at: (String, u64),
    minis: HashMap<String, Arc<Mini>>,
    /// The song whose map is open, by its file.
    picked: Option<String>,
    /// The library row under the keyboard.
    cursor: usize,
    /// The set's song under the keyboard or last touched.
    item: Option<usize>,
    gap: Option<usize>,
    offers: Vec<(usize, Chem)>,
    /// What fits next, for the set's state and the place after the song picked.
    next: Vec<(usize, Chem)>,
    next_at: Option<(u64, usize)>,
    /// Each set's energy and key place per song, for the sparkline in its row.
    sparks: Vec<Vec<(f32, u8)>>,
    sparks_at: Option<(u64, usize)>,
    join: Option<usize>,
    sheet: bool,
    worked: Worked,
    rev: u64,
    worked_rev: u64,
    /// A set was made or changed since the joins were last worked out: the next working out is logged.
    edited: bool,
    /// How long the joins of the open set took to work out, in ms.
    worked_ms: f64,
    scroll: [f32; 3],
    /// Where each pane was drawn, for the wheel: list, journey, inspector.
    areas: [Rect; 3],
    /// Where each of the set's songs was drawn, for a song moved by drag.
    places: Vec<Rect>,
    /// A song of the set being moved: from where, and the finger's height.
    moving: Option<(usize, f32)>,
    /// A library song carried to the set.
    carry: Option<(usize, (f32, f32))>,
    changed: Option<Instant>,
    /// The part open before the last switch, its lit pill gliding from there: home when `None`.
    tab_from: Option<(u8, Instant)>,
    /// Where the open map's parts were drawn.
    parts: Vec<Rect>,
    pub(crate) mix: mixes::Mixer,
    desk: sets::Desk,
    inbox: inbox::Inbox,
    track: track::Editor,
    home: home::Home,
    maker: make::Maker,
}

/// The panes of the view at a size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panes {
    pub head: Rect,
    pub cols: [Rect; 3],
    pub sheet: Option<Rect>,
}

/// One colour per kind of section, told apart by eyes that mix red and green; used wherever a section is drawn.
pub fn colour(kind: PhraseKind) -> u32 {
    match kind {
        PhraseKind::Intro => rgb(0x56b4e9),
        PhraseKind::Verse => rgb(0x2f74c0),
        PhraseKind::Build => rgb(0xf0e442),
        PhraseKind::Chorus => rgb(0xcc79a7),
        PhraseKind::Drop => rgb(0xe8641a),
        PhraseKind::Breakdown => rgb(0x009e73),
        PhraseKind::Outro => rgb(0x5a7fa0),
    }
}

/// The panes for an area: wide windows give each its column, a phone on its side two with the third as a sheet
/// from the right. Prepare is drawn on its side only.
pub fn layout(r: Rect, section: u8, sheet: bool) -> Panes {
    let hh = if r.w < WIDE { 48.0 } else { 44.0 };
    let head = Rect::new(r.x, r.y, r.w, hh);
    let b = Rect::new(r.x, r.y + hh, r.w, r.h - hh);
    let split = |a: f32, c: f32| {
        let (a, c) = (a.round(), c.round());
        [Rect::new(b.x, b.y, a, b.h), Rect::new(b.x + a, b.y, b.w - a - c, b.h), Rect::new(b.x + b.w - c, b.y, c, b.h)]
    };
    let (cols, side) = if r.w >= WIDE {
        if section == SONGS { (split(0.0, (b.w * 0.42).min(760.0)), false) } else { (split(240.0, 400.0), false) }
    } else {
        (split(if section == SONGS { 0.0 } else { (b.w * 0.24).clamp(170.0, 230.0) }, 0.0), true)
    };
    let sheet = (sheet && side).then(|| {
        let w = (b.w * 0.56).min(520.0).round();
        Rect::new(b.x + b.w - w, b.y, w, b.h)
    });
    Panes { head, cols, sheet }
}

/// Where the lit section pill is `k` of the way through a switch from `from` to `to` (in tab places), and how
/// much it is stretched there; `None` when there is nothing to glide from.
fn tab_glide(from: Option<f32>, to: f32, k: f32) -> Option<(f32, f32)> {
    let from = from.filter(|f| (f - to).abs() > 0.01)?;
    let k = k.clamp(0.0, 1.0);
    // Ease out with a hint of overshoot so it lands like the home's springs, then settles.
    let e = if k >= 1.0 { 1.0 } else { 1.0 - (-6.0 * k).exp() * (5.0 * k).cos() };
    Some((from + (to - from) * e, (std::f32::consts::PI * k).sin() * (to - from).abs().min(2.0) * 0.5))
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

fn fold(s: &str) -> String {
    crate::library::fold(s)
}

/// The keys of a set that fit in `room`: whole keys only, the rest told as a count.
fn fitted_keys(p: &Painter, keys: &[String], room: f32) -> String {
    let all = keys.join(" ");
    if p.text_width(SOFT, &all) <= room {
        return all;
    }
    let mut shown = keys.len();
    while shown > 0 {
        shown -= 1;
        let line = format!("{} +{}", keys[..shown].join(" "), keys.len() - shown);
        if p.text_width(SOFT, line.trim_start()) <= room {
            return line.trim_start().to_string();
        }
    }
    String::new()
}

fn key_words(k: Option<MusicKey>) -> String {
    k.map_or_else(|| "key unknown".into(), |k| format!("{} ({})", k.name(), k.wheel()))
}

/// The keys beside one on the wheel of keys: a fifth either way and the relative major or minor.
fn neighbours(k: MusicKey) -> String {
    let rel = MusicKey { tonic: (k.tonic + if k.minor { 3 } else { 9 }) % 12, minor: !k.minor };
    [MusicKey { tonic: (k.tonic + 7) % 12, ..k }, MusicKey { tonic: (k.tonic + 5) % 12, ..k }, rel]
        .iter()
        .map(|n| n.wheel())
        .collect::<Vec<_>>()
        .join(", ")
}

impl Prepare {
    /// Whether something in the view is still settling, so frames are wanted.
    pub fn moving(&self) -> bool {
        self.changed.is_some_and(|t| crate::clock::elapsed(t) < SETTLE)
            || self.moving.is_some()
            || self.carry.is_some()
            || self.desk.drawing.is_some()
            || self.desk.lane.moving()
            || self.mix.moving()
            || self.find.busy()
            || self.track.moving()
            || self.home_moving()
    }

    /// Whether the home's ground drifts on its own this frame, for the pacer's slow rate.
    pub fn drifting(&self, s: &State) -> bool {
        self.home_drifting(s)
    }

    fn touched(&mut self) {
        self.rev += 1;
        self.edited = true;
        self.changed = Some(crate::clock::now());
        if !cfg!(test) {
            set::save(&self.sets);
        }
    }

    fn set(&self) -> Option<&set::Set> {
        self.sets.sets.get(self.open)
    }

    /// Keeps the pool, the rows, the set's figures and the chemistry of the rows in step with the library, the
    /// maps and the search; each is worked out again only when what it rests on changed.
    fn refresh(&mut self, s: &State) {
        if !self.loaded {
            self.loaded = true;
            if !cfg!(test) {
                self.sets = set::load();
            }
        }
        let progress = map::progress();
        let at = (progress.0, progress.1, s.entries.len());
        let mapping = progress.0 < progress.1 && at.2 == self.pool_at.2;
        let due = !mapping || self.pooled_when.is_none_or(|t| crate::clock::elapsed(t) >= POOL_EVERY);
        if at != self.pool_at && due {
            self.pooled_when = Some(crate::clock::now());
            // A song whose map is the one pooled before keeps its pick: only the new maps are worked out.
            let mut old: Vec<Option<Pick>> = std::mem::take(&mut self.pool).into_iter().map(Some).collect();
            let pooled = std::mem::take(&mut self.pooled);
            self.pool = s
                .entries
                .iter()
                .filter_map(|e| {
                    let path = e.path()?;
                    let m = map::get(path)?;
                    let name = path.to_string_lossy();
                    let kept = pooled.get(&*name).and_then(|&k| old.get_mut(k)?.take()).filter(|x| {
                        x.map.as_ref().is_some_and(|y| Arc::ptr_eq(y, &m))
                            && *x.song.artist == *e.artist
                            && *x.song.title == *e.title
                    });
                    Some(kept.unwrap_or_else(|| {
                        let (traits, song) = (Traits::of(&m, &e.artist, None), Song::new(&name, &e.artist, &e.title));
                        Pick { song, traits, seconds: m.duration, map: Some(m) }
                    }))
                })
                .collect();
            self.pooled = self.pool.iter().enumerate().map(|(k, x)| (x.song.path.clone(), k)).collect();
            // A map counted done may land a moment later: look again next frame until the pool has them all.
            // Bounded, as a map may be counted for a file the library no longer lists.
            let short = self.pool.len() < progress.0.min(s.entries.len());
            self.pool_tries = if short { self.pool_tries + 1 } else { 0 };
            self.pool_at = if short && self.pool_tries < 30 { (usize::MAX, 0, 0) } else { at };
            self.minis.clear();
            self.rev += 1;
        }
        self.list_rows(s);
        if self.worked_rev != self.rev {
            self.worked_rev = self.rev;
            // Borrowed: counted again at every song mapped, a copy of each row's path was a frame's 20000 allocations.
            let path = |i: usize| s.entries[i].path().map(|x| x.to_string_lossy());
            let done = self.rows.iter().filter(|&&i| path(i).is_some_and(|x| self.pooled.contains_key(&*x))).count();
            self.mapped = (done, self.rows.len());
            self.work(s);
        }
    }

    fn work(&mut self, s: &State) {
        let Some(st) = self.sets.sets.get(self.open) else {
            self.worked = Worked::default();
            self.offers.clear();
            return self.fit_rows(s);
        };
        let t = Instant::now();
        let at: Vec<Option<usize>> = st.songs.iter().map(|x| set::find(x, &self.pool)).collect();
        let found = set::joins(st, &self.pool);
        let joins = (0..st.songs.len().saturating_sub(1))
            .map(|i| {
                let (a, b) = (at[i]?, at[i + 1]?);
                let (x, y) = (&self.pool[a], &self.pool[b]);
                let mut c = chem::chem(&x.traits, &y.traits, x.map.as_deref(), y.map.as_deref(), None, st.curve(i));
                c.join = st.songs[i].join.or(found.get(i).copied()).unwrap_or(c.join);
                Some(c)
            })
            .collect();
        let sung = at.iter().map(|a| a.map_or(0, |a| (self.pool[a].traits.sung * 100.0) as u8)).collect();
        self.worked =
            Worked { flags: set::check(st, &self.pool), totals: set::totals(st, &self.pool), at, joins, sung };
        self.worked_ms = t.elapsed().as_secs_f64() * 1e3;
        if std::mem::take(&mut self.edited) {
            crate::log::note(&format!(
                "Prepare set \"{}\" made or changed: {} songs, {:.0} min, joins worked out in {:.1} ms",
                st.name,
                st.songs.len(),
                self.worked.totals.seconds / 60.0,
                self.worked_ms
            ));
        }
        self.offers = self.gap.map(|g| set::suggest(st, g.min(st.songs.len()), &self.pool, OFFER)).unwrap_or_default();
        self.fit_rows(s);
    }

    /// The chemistry of every row with the song picked, or with the set's last song when none is.
    fn fit_rows(&mut self, s: &State) {
        let from = self.picked.clone().or_else(|| self.set().and_then(|x| x.songs.last()).map(|x| x.path.clone()));
        let key = (from.clone().unwrap_or_default(), self.rev);
        if key == self.fit_at {
            return;
        }
        self.fit_at = key;
        // By the pool's index: a search through the pool for each row grew as the rows times the pool.
        let traits = |path: &str| self.pooled.get(path).map(|&k| &self.pool[k].traits);
        let base: Option<&Traits> = from.as_deref().and_then(traits);
        self.fit = self
            .rows
            .iter()
            .map(|&i| {
                let path = s.entries[i].path()?.to_string_lossy();
                Some(chem::quick(base?, traits(&path)?, chem::Curve::Hold))
            })
            .collect();
        self.sort_by_fit();
    }

    fn mini(&mut self, path: &str) -> Option<Arc<Mini>> {
        if let Some(m) = self.minis.get(path) {
            return Some(m.clone());
        }
        let full = map::get(std::path::Path::new(path))?;
        let m = Arc::new(Mini::of(&full));
        self.minis.insert(path.into(), m.clone());
        Some(m)
    }

    fn picked_entry(&self, s: &State) -> Option<usize> {
        let p = self.picked.as_deref()?;
        s.entries.iter().position(|e| e.path().is_some_and(|x| x.to_string_lossy() == p))
    }

    fn song_of(s: &State, row: usize) -> Option<Song> {
        let e = s.entries.get(row)?;
        Some(Song::new(&e.path()?.to_string_lossy(), &e.artist, &e.title))
    }

    fn ensure_set(&mut self) -> usize {
        if self.sets.sets.is_empty() {
            self.open = self.sets.new_set("My first set");
        }
        self.open.min(self.sets.sets.len() - 1)
    }

    fn add(&mut self, song: Song, at: Option<usize>) {
        let i = self.ensure_set();
        map::first(std::path::Path::new(&song.path));
        self.sets.add(i, song, at);
        self.touched();
    }

    fn open_gap(&mut self, g: usize) {
        self.desk.fix = None;
        self.desk.front = Some(sets::Front::Gap);
        self.gap = Some(g);
        self.join = None;
        self.sheet = true;
        self.rev += 1;
        self.changed = Some(crate::clock::now());
    }
}

impl State {
    /// A finger held on Prepare, or a right click there: a clip's menu.
    pub(crate) fn prepare_hold(&mut self, t: Prep, at: (f32, f32)) {
        match t {
            Prep::Mix(m) => self.prepare.mix_hold(m, at),
            // On a phone a held song lifts to be moved, so a finger's drag on the list can scroll it.
            Prep::Item(i) => self.prepare.moving = Some((i, at.1)),
            Prep::Lane(l) => self.prepare.lane_hold(l, at),
            Prep::Find(b) => self.with_prepare(|pr, s| pr.find_hold(b, s)),
            _ => {}
        }
    }

    /// Two fingers on the mix timeline (their gap), or a trackpad's pinch (`by`): the timeline zooms.
    pub(crate) fn prepare_pinch(&mut self, x: f32, gap: Option<f32>, by: f32) -> bool {
        let pr = &mut self.prepare;
        if self.view != View::Prepare {
            return false;
        }
        if pr.section == SETS && pr.desk.lane.on {
            pr.desk.lane.pinch(x, gap, by);
            return true;
        }
        if pr.section != MIX {
            return false;
        }
        pr.mix_pinch(x, gap, by);
        true
    }

    fn with_prepare<R>(&mut self, f: impl FnOnce(&mut Prepare, &mut State) -> R) -> R {
        let mut pr = std::mem::take(&mut self.prepare);
        let r = f(&mut pr, self);
        self.prepare = pr;
        r
    }

    pub(crate) fn prepare_press(&mut self, t: Prep) {
        self.with_prepare(|pr, s| pr.press(s, t));
    }

    pub(crate) fn prepare_drag(&mut self, t: Prep, x: f32, y: f32, delta: (f32, f32)) {
        self.with_prepare(|pr, _| pr.drag(t, x, y, delta));
    }

    /// A finger lifted from Prepare: a song carried or moved is put down. True when it was.
    pub(crate) fn prepare_release(&mut self, at: (f32, f32)) -> bool {
        self.with_prepare(|pr, s| pr.release(s, at))
    }

    pub(crate) fn prepare_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        if self.view != View::Prepare {
            return false;
        }
        let ctrl = self.wheel_mods.ctrl;
        let pr = &mut self.prepare;
        if pr.maker.open {
            pr.make_wheel(dy);
            return true;
        }
        if pr.section == MIX {
            return pr.mix_wheel(x, y, dy, ctrl);
        }
        if pr.section == INBOX {
            if !pr.lyric_wheel(dy) {
                pr.inbox_wheel(dy);
            }
            return true;
        }
        if pr.track.is_open() {
            return pr.track_wheel(x, y, dy, ctrl);
        }
        if pr.section == SETS && pr.desk.lane.on && pr.areas[1].hit(x, y) {
            pr.desk.lane.wheel(x, dy, ctrl);
            return true;
        }
        let Some(n) = pr.areas.iter().position(|a| a.hit(x, y)) else { return false };
        pr.scroll[n] = (pr.scroll[n] - dy).max(0.0);
        true
    }

    /// The keys of Prepare: arrows walk the list, Enter adds or opens, Delete takes out, Ctrl+Z undoes.
    pub(crate) fn prepare_key(&mut self, key: Key, m: Mods) -> bool {
        if self.view != View::Prepare {
            return false;
        }
        self.with_prepare(|pr, s| pr.key(s, key, m))
    }
}

impl Prepare {
    fn press(&mut self, s: &mut State, t: Prep) {
        self.refresh(s);
        if !matches!(t, Prep::Lane(_)) {
            self.desk.lane.menu = None;
        }
        if self.home_press(s, t) || self.sets_press(s, t) {
            return;
        }
        match t {
            Prep::Lane(l) => self.lane_press(s, l),
            Prep::Mix(m) => self.mix_press(s, m),
            Prep::Find(b) => self.find_press(s, b),
            Prep::Track(x) => self.track_press(s, x),
            Prep::Make(m) => self.make_press(s, m),
            Prep::Section(n) => {
                self.maker.open = false;
                if self.track.is_open() {
                    self.track_press(s, Tk::Close);
                }
                self.tab_from = (self.home.out && !self.maker.open).then(|| (self.section, crate::clock::now()));
                self.section = n;
                self.home.out = true;
                self.sheet = false;
                self.changed = Some(crate::clock::now());
            }
            Prep::Row(i) => {
                let path = s.entries.get(i).and_then(|e| e.path()).map(|p| p.to_string_lossy().into_owned());
                self.cursor = self.rows.iter().position(|&r| r == i).unwrap_or(self.cursor);
                self.picked = path;
                self.gap = None;
                self.join = None;
                self.sheet = true;
                self.rev += 1;
            }
            Prep::MapNow => {
                if let Some(p) = &self.picked {
                    map::now(&[std::path::PathBuf::from(p)], map::Push::Now);
                    let held = match map::status().rule {
                        Some(map::Rule::Stop(why)) => format!(", once it is not that {why}"),
                        _ => String::new(),
                    };
                    s.toast = Some((format!("This song is mapped now{held}"), crate::clock::now()));
                }
            }
            Prep::MapAgain => {
                if let Some(p) = &self.picked {
                    map::again(std::path::Path::new(p));
                    s.toast = Some(("A fresh map of this song is made now".into(), crate::clock::now()));
                }
            }
            Prep::Inbox(b) => self.inbox_press(s, b),
            Prep::AddPicked => {
                if let Some(song) = self.picked_entry(s).and_then(|i| Self::song_of(s, i)) {
                    let at = self.gap;
                    self.add(song, at);
                    if let Some(g) = &mut self.gap {
                        *g += 1;
                    }
                }
            }
            Prep::Part(n) => {
                let Some(row) = self.picked_entry(s) else { return };
                self.cursor = self.rows.iter().position(|&r| r == row).unwrap_or(self.cursor);
                self.track_part(s, n);
            }
            Prep::CloseSheet => {
                self.sheet = false;
                self.gap = None;
                self.join = None;
                let lane = std::mem::take(&mut self.desk.lane);
                self.desk = sets::Desk { touch: self.desk.touch, lane, ..sets::Desk::default() };
            }
            Prep::OpenSet(i) => {
                self.open = i;
                self.item = None;
                self.gap = None;
                self.join = None;
                self.rev += 1;
            }
            Prep::NewSet => {
                self.open = self.sets.new_set(&format!("Set {}", self.sets.sets.len() + 1));
                self.touched();
            }
            Prep::Duplicate if self.set().is_some() => {
                self.open = self.sets.duplicate(self.open);
                self.touched();
            }
            Prep::Item(i) => {
                self.item = Some(i);
                self.picked = self.set().and_then(|x| x.songs.get(i)).map(|x| x.path.clone());
                self.desk.front = Some(sets::Front::Song);
                self.rev += 1;
            }
            Prep::Pin(i) => {
                let on = self.set().and_then(|x| x.songs.get(i)).is_some_and(|x| x.pinned);
                self.sets.pin(self.open, i, !on);
                self.touched();
            }
            Prep::Remove(i) => {
                self.sets.remove(self.open, i);
                self.item = None;
                self.touched();
            }
            Prep::Gap(g) => self.open_gap(g),
            Prep::Join(i) => {
                self.join = Some(i);
                self.desk.front = Some(sets::Front::Join);
                self.sheet = true;
            }
            Prep::Next(n) => {
                if let (Some((_, at)), Some((k, _))) = (self.next_at, self.next.get(n)) {
                    let song = self.pool[*k].song.clone();
                    self.add(song, Some(at));
                    self.item = Some(at);
                }
            }
            Prep::Offer(n) => {
                if let (Some(g), Some((k, _))) = (self.gap, self.offers.get(n)) {
                    let song = self.pool[*k].song.clone();
                    self.add(song, Some(g));
                    self.gap = Some(g + 1);
                }
            }
            Prep::Undo => {
                if self.sets.undo() {
                    self.touched();
                }
            }
            Prep::Redo => {
                if self.sets.redo() {
                    self.touched();
                }
            }
            Prep::Fill if self.set().is_some() => {
                if self.set().is_some_and(|x| x.minutes == 0) {
                    let st = self.sets.sets[self.open].clone();
                    self.sets.edit(self.open, &st.notes, 60, st.shape);
                }
                self.sets.fill(self.open, &self.pool);
                self.touched();
            }
            Prep::Play => self.play_from(s, 0),
            Prep::Way(n) => self.replan(|j| j.style = WAYS[usize::from(n) % WAYS.len()]),
            Prep::Bars(d) => self.replan(|j| {
                let steps = [2, 4, 8, 16, 32];
                let k = steps.iter().position(|&b| b >= j.bars).unwrap_or(2) as i32 + i32::from(d);
                j.bars = steps[k.clamp(0, 4) as usize];
            }),
            Prep::Exit(bar) => self.replan(|j| j.out_bar = u32::from(bar)),
            Prep::Entry(bar) => self.replan(|j| j.in_bar = u32::from(bar)),
            _ => {}
        }
    }

    fn replan(&mut self, f: impl FnOnce(&mut Join)) {
        let Some(i) = self.join else { return };
        let Some(c) = self.worked.joins.get(i).cloned().flatten() else { return };
        let mut j = c.join;
        f(&mut j);
        self.sets.plan(self.open, i, j);
        self.touched();
    }

    /// Hands the open set from song `from` to the decks: its songs go to the automix list in order, and the decks
    /// come up.
    fn play_from(&mut self, s: &mut State, from: usize) {
        let Some(st) = self.set() else { return };
        let keys: Vec<String> = st
            .songs
            .iter()
            .skip(from)
            .filter_map(|x| s.entries.iter().find(|e| e.path().is_some_and(|p| p.to_string_lossy() == x.path.as_str())))
            .map(crate::state::entry_key)
            .collect();
        let n = keys.len();
        s.queue = keys.into_iter().map(|k| (k, Vec::new())).collect();
        crate::log::note(&format!(
            "Prepare plays the set \"{}\": {n} songs in order to the automix, {:.0} min, joins worked out in {:.1} ms",
            st.name,
            self.worked.totals.seconds / 60.0,
            self.worked_ms
        ));
        s.toast =
            Some((format!("{n} songs of {} are in the automix list: start the automix", st.name), crate::clock::now()));
        s.view = View::Dj;
    }

    fn drag(&mut self, t: Prep, x: f32, y: f32, delta: (f32, f32)) {
        if self.sets_drag(t, x, y) {
            return;
        }
        match t {
            Prep::Lane(l) => self.lane_drag(l, x, delta),
            Prep::Mix(m) => self.mix_drag(m, x, y, delta),
            Prep::Track(t) => self.track_drag(t, delta.0, delta.1),
            Prep::Find(b) => self.find_drag(b, x, y, delta),
            Prep::Make(m) => self.make_drag(m, delta.1),
            Prep::Inbox(Ib::Lyric(l)) => self.lyric_drag(l, x, delta.1),
            Prep::List => self.scroll[0] = (self.scroll[0] - delta.1).max(0.0),
            Prep::Item(_) if self.moving.is_some() => self.moving = self.moving.map(|(f, _)| (f, y)),
            Prep::Item(_) | Prep::Journey | Prep::Join(_) | Prep::Gap(_) => {
                self.scroll[1] = (self.scroll[1] - delta.1).max(0.0);
            }
            Prep::Sets | Prep::OpenSet(_) => self.scroll[0] = (self.scroll[0] - delta.1).max(0.0),
            Prep::Sheet | Prep::Offer(_) => self.scroll[2] = (self.scroll[2] - delta.1).max(0.0),
            _ => {}
        }
    }

    /// The place in the set a height falls at, by where the songs were drawn.
    fn place_at(&self, y: f32) -> usize {
        self.places.iter().position(|r| y < r.y + r.h * 0.5).unwrap_or(self.places.len())
    }

    fn release(&mut self, s: &mut State, at: (f32, f32)) -> bool {
        if self.mix_release()
            || self.lane_release()
            || self.sets_release()
            || self.find_release(s)
            || self.track_release(s)
        {
            return true;
        }
        if let Some((from, _)) = self.moving.take() {
            let to = (self.places.iter().enumerate()).filter(|&(k, r)| k != from && r.y + r.h * 0.5 < at.1).count();
            if to != from {
                self.sets.move_song(self.open, from, to);
                self.item = Some(to);
                self.touched();
            }
            return true;
        }
        if let Some((row, _)) = self.carry.take() {
            if self.areas[1].hit(at.0, at.1)
                && let Some(song) = Self::song_of(s, row)
            {
                let place = self.place_at(at.1);
                self.add(song, Some(place));
            }
            return true;
        }
        false
    }

    fn key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        self.refresh(s);
        if self.section == INBOX && self.lyric_key(s, key, m) {
            return true;
        }
        if self.track.is_open() && key == Key::Escape {
            self.track_press(s, Tk::Close);
            return true;
        }
        if self.track.is_open() && self.track_key(s, key, m) {
            return true;
        }
        if key == Key::Escape && self.desk.lane.menu.take().is_some() {
            return true;
        }
        if self.section == MIX {
            let open = self.mix.open.is_some();
            let m = match key {
                Key::Char('z') if m.ctrl && m.shift => Mx::Redo,
                Key::Char('z') if m.ctrl => Mx::Undo,
                Key::Char('y') if m.ctrl => Mx::Redo,
                Key::Char(' ') if open => Mx::Preview,
                Key::Char('c') if m.ctrl && open => Mx::Copy,
                Key::Char('v') if m.ctrl && open => Mx::Op(mixes::Op::Paste),
                Key::Char('e') if m.ctrl && open => Mx::Export,
                Key::Char('=' | '+') if open => Mx::Zoom(1),
                Key::Char('-') if open => Mx::Zoom(-1),
                Key::Left if open => Mx::Head(-1),
                Key::Right if open => Mx::Head(1),
                Key::Home if open => Mx::Head(0),
                Key::Delete | Key::Backspace if open => Mx::Op(mixes::Op::Remove),
                Key::Escape => match self.mix.back() {
                    Some(m) => m,
                    None => return false,
                },
                Key::Tab if m.ctrl => {
                    self.press(s, Prep::Section((self.section + 1) % SECTIONS.len() as u8));
                    return true;
                }
                _ => return false,
            };
            self.mix_press(s, m);
            return true;
        }
        if self.section == SONGS && self.find_key(s, key, m) {
            return true;
        }
        let in_sets = self.section == SETS;
        if in_sets && self.desk.lane.on && !self.sheet && self.lane_key(s, key, m) {
            return true;
        }
        let count = if in_sets { self.set().map_or(0, |x| x.songs.len()) } else { self.rows.len() };
        let step = |at: usize, d: i32| (at as i32 + d).clamp(0, count.max(1) as i32 - 1) as usize;
        match key {
            Key::Char('z') if m.ctrl && m.shift => self.press(s, Prep::Redo),
            Key::Char('z') if m.ctrl => self.press(s, Prep::Undo),
            Key::Char('y') if m.ctrl => self.press(s, Prep::Redo),
            Key::Up | Key::Down => {
                let d = if key == Key::Up { -1 } else { 1 };
                if in_sets {
                    let i = step(self.item.unwrap_or(0), d);
                    if m.alt
                        && let Some(from) = self.item
                    {
                        self.sets.move_song(self.open, from, i);
                        self.touched();
                    }
                    self.press(s, Prep::Item(i));
                } else if let Some(&row) = self.rows.get(step(self.cursor, d)) {
                    self.press(s, Prep::Row(row));
                    self.find.follow = true;
                }
            }
            Key::Enter if in_sets => self.open_gap(self.item.map_or(count, |i| i + 1)),
            Key::Enter => {
                let at = self.gap;
                if let Some(song) = self.rows.get(self.cursor).and_then(|&r| Self::song_of(s, r)) {
                    self.add(song, at);
                }
            }
            Key::Delete | Key::Backspace if in_sets => {
                if let Some(i) = self.item {
                    self.press(s, Prep::Remove(i));
                }
            }
            Key::Escape if self.sheet => self.press(s, Prep::CloseSheet),
            Key::Char('t') if in_sets && !m.ctrl => self.press(s, Prep::Lane(Ln::Mode)),
            Key::Tab if m.ctrl => self.press(s, Prep::Section((self.section + 1) % SECTIONS.len() as u8)),
            _ => return false,
        }
        true
    }
}

const WAYS: [Way; 5] = [Way::Blend, Way::Cut, Way::LoopOut, Way::EchoOut, Way::Decide];

fn folder() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("sets"))
}

/// Draws Prepare in `r`.
pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    let mut pr = std::mem::take(&mut s.prepare);
    pr.refresh(s);
    pr.paint(p, s, r);
    pr.jobs_sheet(p, s, r);
    s.prepare = pr;
}

fn chip(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, t: Prep) {
    let round = r.h.min(r.w) * 0.5;
    if on {
        p.glow(r.x, r.y + 3.0, r.w, r.h, round, 10.0, fade(ACCENT, 0x50));
        p.gradient(r.x, r.y, r.w, r.h, round, rgb(0xff6fba), ACCENT, 0.0, 0);
    } else {
        let fill = if s.pressed(Target::Prepare(t)) { 0x26 } else { 0x0e };
        p.outlined(r.x, r.y, r.w, r.h, round, fade(rgb(0xffffff), fill), 1.0, fade(rgb(0xffffff), 0x1c));
    }
    let size = if p.text_width(CHIP, label) + 12.0 <= r.w { CHIP } else { LABEL };
    theme::centred(p, r, Style { colour: if on { rgb(0x151329) } else { TEXT }, ..size }, label);
    hit(s, r, Target::Prepare(t));
}

/// A row of chips from `x`, each as wide as its words; returns where the row ended.
fn chips(p: &mut Painter, s: &mut State, x: f32, y: f32, h: f32, items: &[(&str, bool, Prep)]) -> f32 {
    let mut x = x;
    for &(label, on, t) in items {
        let w = (p.text_width(CHIP, label) + 22.0).max(h);
        chip(p, s, Rect::new(x, y, w, h), label, on, t);
        x += w + 6.0;
    }
    x
}

fn figure(p: &mut Painter, r: Rect, score: Option<f32>) {
    match score {
        Some(v) => {
            p.rect(r.x, r.y, r.w, r.h, r.h * 0.5, fade(chem::colour(v), 0x38));
            p.outlined(r.x, r.y, r.w, r.h, r.h * 0.5, 0, 1.0, chem::colour(v));
            theme::centred(p, r, Style { colour: chem::colour(v), ..LABEL }, &format!("{:.0}", v * 100.0));
        }
        None => theme::centred(p, r, SOFT, "-"),
    }
}

/// A miniature of a song: its sections in colour, the singing over them.
fn miniature(p: &mut Painter, m: &Mini, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 3.0, theme::WELL);
    for &(a, b, kind, sure, _) in &m.parts {
        let alpha = 0x70 + u32::from(sure.min(100)) * 0x8f / 100;
        p.rect(r.x + a * r.w, r.y, ((b - a) * r.w - 1.0).max(1.0), r.h, 2.0, fade(colour(kind), alpha));
    }
    let step = r.w / VOICE_POINTS as f32;
    for (k, &v) in m.voice.iter().enumerate() {
        if v > 12 {
            let h = (f32::from(v) / 100.0 * r.h * 0.8).max(1.5);
            p.rect(r.x + k as f32 * step + step * 0.3, r.y + r.h - h, step * 0.4, h, 1.0, fade(rgb(0xffffff), 0xc0));
        }
    }
}

impl Prepare {
    fn paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let ground = (!self.home.out).then(|| self.ground(s));
        home::backdrop(p, r, ground);
        self.desk.touch = r.w < WIDE;
        let all = r;
        let tray = !self.find.marks.shortlist().is_empty();
        let r = if tray { Rect::new(r.x, r.y, r.w, r.h - browse::TRAY) } else { r };
        let sheet = self.sheet && !self.fronts().is_empty();
        let panes = layout(r, self.section, sheet);
        self.head(p, s, panes.head);
        let hh = panes.head.h;
        let body = Rect::new(r.x, r.y + hh, r.w, r.h - hh);
        if self.maker.open {
            return self.make_paint(p, s, body);
        }
        if !self.home.out {
            return self.home_paint(p, s, body);
        }
        if self.section == INBOX {
            return self.inbox_paint(p, s, body);
        }
        self.track_tick(s);
        if self.section == MIX {
            self.mix_paint(p, s, body);
        } else if self.track.is_open() {
            self.track_paint(p, s, body);
        } else {
            self.sections(p, s, r, panes);
        }
        if tray {
            self.tray(p, s, Rect::new(r.x, r.y + r.h, r.w, browse::TRAY));
            if self.find.tray_open {
                self.tray_list(p, s, r);
            }
        }
        self.edit_sheet(p, s, all);
        if self.section == SETS {
            self.lane_menu(p, s, all);
        }
        if let Some((row, (x, y))) = self.carry
            && let Some(e) = s.entries.get(row)
        {
            p.layer();
            let w = (p.text_width(BODY, &e.title) + 24.0).min(320.0);
            p.glass(x - w * 0.5, y - 18.0, w, 36.0, 18.0, fade(ACCENT, 0x60), 0, 1.0);
            p.text_in(x - w * 0.5 + 12.0, y + 4.0, w - 24.0, BODY, &e.title);
        }
    }

    fn sections(&mut self, p: &mut Painter, s: &mut State, r: Rect, panes: Panes) {
        self.areas = [Rect::default(); 3];
        self.places.clear();
        self.parts.clear();
        let [a, b, c] = panes.cols;
        if self.section == SONGS {
            self.songs(p, s, if r.w >= WIDE { b } else { Rect::new(a.x, a.y, r.w, a.h) });
            if c.w > 0.0 {
                self.inspector(p, s, c);
            }
        } else {
            // On a phone the timeline takes the sets' column too.
            let roomy = self.desk.lane.on && self.desk.touch && a.w > 0.0;
            let b = if roomy { Rect::new(a.x, b.y, b.x + b.w - a.x, b.h) } else { b };
            if a.w > 0.0 && !roomy {
                self.set_list(p, s, a);
            }
            self.journey(p, s, b);
            if c.w > 0.0 {
                self.inspector(p, s, c);
            }
        }
        if let Some(sh) = panes.sheet {
            self.sheet_over(p, s, sh, r);
        }
    }

    fn head(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.gradient(r.x, r.y, r.w, r.h, 0.0, fade(rgb(0x000000), 0x60), fade(rgb(0x000000), 0x20), 0.0, 0);
        p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, fade(rgb(0xffffff), 0x14));
        let h = r.h - 8.0;
        let jobs = self.jobs_chip(p, s, r.x + r.w - 10.0, r.y + 4.0, 150.0, h);
        // Home first, then each part in words, the open one lit in its own colour.
        let at_home = !self.home.out;
        let home = Rect::new(r.x + 6.0, r.y, 48.0, r.h);
        if at_home {
            p.glow(home.x + 8.0, r.y + 6.0, 32.0, h - 4.0, 12.0, 10.0, fade(ACCENT, 0x50));
        }
        let ink = if at_home { ACCENT } else { TEXT };
        crate::listen::glass::mark(p, crate::listen::glass::Mark::Home, (home.x + 24.0, r.y + r.h * 0.5), 9.0, ink);
        hit(s, home, Target::Prepare(Prep::Home));
        let x = home.x + home.w + 4.0;
        let tw = ((r.x + r.w - x - jobs - 24.0) / SECTIONS.len() as f32).clamp(60.0, 112.0);
        // The lit pill glides from the part left to the one opened, stretching a little on the way.
        let calm = s.settings.on(crate::settings::Opt::Calm);
        let glide = self.tab_from.filter(|_| !calm && !at_home && !self.maker.open).and_then(|(from, t)| {
            let k = crate::clock::elapsed(t).as_secs_f32() / SETTLE.as_secs_f32();
            (k < 1.0).then(|| tab_glide(Some(f32::from(from)), f32::from(self.section), k)).flatten()
        });
        if let Some((at, stretch)) = glide {
            let tint = home::TINTS[usize::from(self.section)];
            let w = tw - 6.0 + stretch * tw * 0.35;
            let left = (x + at * tw + 3.0 - (w - tw + 6.0) * 0.5).max(x);
            let w = w.min(x + tw * SECTIONS.len() as f32 - left);
            let pill = Rect::new(left, r.y + 6.0, w, h - 4.0);
            p.glow(pill.x, pill.y + 4.0, pill.w, pill.h, pill.h * 0.5, 12.0, fade(tint, 0x40));
            p.outlined(pill.x, pill.y, pill.w, pill.h, pill.h * 0.5, fade(tint, 0x30), 1.0, fade(tint, 0xc0));
        }
        for (n, name) in SECTIONS.iter().enumerate() {
            let b = Rect::new(x + n as f32 * tw, r.y, tw, r.h);
            let on = !at_home && !self.maker.open && usize::from(self.section) == n;
            let tint = home::TINTS[n];
            let pill = Rect::new(b.x + 3.0, r.y + 6.0, b.w - 6.0, h - 4.0);
            if on && glide.is_none() {
                p.glow(pill.x, pill.y + 4.0, pill.w, pill.h, pill.h * 0.5, 12.0, fade(tint, 0x40));
                p.outlined(pill.x, pill.y, pill.w, pill.h, pill.h * 0.5, fade(tint, 0x30), 1.0, fade(tint, 0xc0));
            } else if s.pressed(Target::Prepare(Prep::Section(n as u8))) {
                p.rect(pill.x, pill.y, pill.w, pill.h, pill.h * 0.5, fade(rgb(0xffffff), 0x18));
            }
            let st = Style::new(13.0, Weight::Semibold, if on { TEXT } else { DIM });
            let w = p.text_width(st, name).min(b.w - 8.0);
            p.text_in(b.x + (b.w - w) * 0.5, r.y + r.h * 0.5 + 4.5, w + 1.0, st, name);
            hit(s, b, Target::Prepare(Prep::Section(n as u8)));
        }
        // Where the DJ is, in words, only past what the lit tab says: the set open, or the maker.
        let wx = x + tw * SECTIONS.len() as f32 + 16.0;
        let room = r.x + r.w - wx - 24.0 - jobs;
        let crumbs = if self.maker.open {
            (if self.maker.list() { "Make a playlist" } else { "Make a set" }).to_string()
        } else if !at_home && self.section == SETS {
            self.set().map_or_else(String::new, |st| st.name.clone())
        } else {
            String::new()
        };
        if room > 160.0 && !crumbs.is_empty() {
            p.text_in(wx, r.y + r.h * 0.5 + 4.0, room, Style { colour: DIM, ..SOFT }, &crumbs);
        }
        // The same source as the rows listed and each row's "not mapped yet".
        let (done, wanted) = self.mapped;
        let words = if wanted == 0 { String::new() } else { format!("{done} of {wanted} songs mapped") };
        let cw = if crumbs.is_empty() { 0.0 } else { p.text_width(SOFT, &crumbs) + 28.0 };
        if room - cw > 150.0 && !words.is_empty() && !at_home && !self.maker.open {
            let wx = wx + cw;
            let room = room - cw;
            p.text_in(wx, r.y + r.h * 0.5 + 2.0, room, SOFT, &words);
            if done < wanted {
                let lw = room.min(180.0);
                p.rect(wx, r.y + r.h * 0.5 + 8.0, lw, 2.0, 1.0, fade(rgb(0xffffff), 0x18));
                p.rect(wx, r.y + r.h * 0.5 + 8.0, lw * done as f32 / wanted as f32, 2.0, 1.0, ACCENT);
            }
        }
    }

    fn journey(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let bh = if self.desk.touch { sets::TOUCH } else { 32.0 };
        let mut y = r.y + 8.0;
        let Some(st) = self.set().cloned() else {
            return empty(
                p,
                Rect::new(r.x, y, r.w, r.h - (y - r.y)),
                "No sets yet",
                "Make one with NEW SET, then add songs from SONGS or with the + between songs.",
            );
        };
        if self.desk.lane.on && !st.songs.is_empty() {
            return self.lane_paint(p, s, &st, Rect::new(r.x, y, r.w, r.y + r.h - y), bh);
        }
        y = self.tools(p, s, r, y, bh);
        // The set in a line, then what fits next; the songs keep the rest of the room.
        y = self.glance(p, s, &st, Rect::new(r.x + 8.0, y, r.w - 16.0, 0.0), bh);
        let area = Rect::new(r.x, y, r.w, r.y + r.h - y);
        self.areas[1] = area;
        hit(s, area, Target::Prepare(Prep::Journey));
        if st.songs.is_empty() {
            chip(p, s, Rect::new(area.x + 12.0, area.y + 8.0, bh, bh), "+", false, Prep::Gap(0));
            return empty(
                p,
                Rect::new(area.x, area.y + bh + 8.0, area.w, area.h - bh - 8.0),
                "An empty set",
                "Tap + for songs that suit, or drag songs from SONGS.",
            );
        }
        let card = if r.w < WIDE { 64.0 } else { 58.0 };
        let gap = if r.w < WIDE { 52.0 } else { 46.0 };
        let total = st.songs.len() as f32 * (card + gap) + gap;
        self.scroll[1] = self.scroll[1].min((total - area.h).max(0.0));
        let settle = self.changed.map_or(1.0, |t| ease(crate::clock::elapsed(t).as_secs_f32() / SETTLE.as_secs_f32()));
        let mut yy = area.y - self.scroll[1];
        for i in 0..st.songs.len() {
            let c = Rect::new(area.x + 10.0, yy, area.w - 20.0, card);
            self.places.push(c);
            // Nothing clips: a card scrolled partly above the journey would lie over the chart, so it waits.
            let lifted = self.moving.is_some_and(|(f, _)| f == i);
            if (lifted || c.y >= area.y - 0.5) && c.y <= area.y + area.h {
                let c = match self.moving {
                    Some((f, fy)) if f == i => Rect::new(c.x, fy - card * 0.5, c.w, c.h),
                    _ => c,
                };
                let on = self.item == Some(i);
                let fresh = on && settle < 1.0;
                let fill = if on { fade(ACCENT, 0x2a) } else { theme::PANEL };
                let offset = if fresh { (1.0 - settle) * 12.0 } else { 0.0 };
                if lifted {
                    p.glow(c.x, c.y, c.w, c.h, 10.0, 12.0, fade(ACCENT, 0x50));
                }
                p.rect(c.x + offset, c.y, c.w, c.h, 10.0, fill);
                self.card(p, s, &st, i, Rect::new(c.x + offset, c.y, c.w, c.h));
            }
            yy += card;
            if i + 1 < st.songs.len() && yy >= area.y - 0.5 && yy <= area.y + area.h {
                self.join_row(p, s, i, Rect::new(area.x + 10.0, yy, area.w - 20.0, gap));
            }
            yy += gap;
        }
        if yy - gap < area.y + area.h && yy - gap >= area.y - 0.5 {
            chip(p, s, Rect::new(area.x + 12.0, yy - gap + 6.0, 120.0, bh.min(gap - 8.0)), "+ ADD", false, {
                Prep::Gap(st.songs.len())
            });
        }
    }

    fn card(&mut self, p: &mut Painter, s: &mut State, st: &set::Set, i: usize, c: Rect) {
        let song = &st.songs[i];
        let sq = (c.h - 20.0).min(44.0);
        let pin = Rect::new(c.x + c.w - 2.0 * sq - 14.0, c.y + (c.h - sq) * 0.5, sq, sq);
        let out = Rect::new(c.x + c.w - sq - 8.0, pin.y, sq, sq);
        // The grip: its number over three lines, a drag on it moves the song.
        let grip = Rect::new(c.x, c.y, 44.0, c.h);
        theme::centred(p, Rect::new(c.x, c.y + 4.0, 44.0, c.h * 0.5 - 4.0), LABEL, &format!("{}", i + 1));
        for k in 0..3 {
            p.rect(c.x + 14.0, c.y + c.h * 0.5 + 4.0 + k as f32 * 5.0, 16.0, 2.0, 1.0, DIM);
        }
        hit(s, grip, Target::Prepare(Prep::Handle(i)));
        let mini_w = (c.w * 0.26).clamp(60.0, 240.0);
        let tw = pin.x - c.x - 56.0 - mini_w - 12.0;
        p.text_in(c.x + 48.0, c.y + c.h * 0.5 - 3.0, tw, BODY, &song.title);
        let pick = self.worked.at.get(i).copied().flatten().map(|k| self.pool[k].clone());
        let facts = pick.as_ref().and_then(|k| k.map.as_ref()).map_or_else(
            || format!("{}  not mapped yet", song.artist),
            |m| {
                format!(
                    "{}  {}  {:.0} BPM  E{}",
                    song.artist,
                    m.key.map_or("-".into(), MusicKey::wheel),
                    m.bpm,
                    m.energy / 10
                )
            },
        );
        p.text_in(c.x + 48.0, c.y + c.h * 0.5 + 12.0, tw, SOFT, &facts);
        if let Some(m) = self.mini(&song.path) {
            miniature(p, &m, Rect::new(pin.x - mini_w - 12.0, c.y + 12.0, mini_w, c.h - 24.0));
        }
        chip(p, s, pin, if song.pinned { "PINNED" } else { "PIN" }, song.pinned, Prep::Pin(i));
        chip(p, s, out, "X", false, Prep::Remove(i));
        hit(s, Rect::new(grip.x + grip.w, c.y, pin.x - grip.x - grip.w - 4.0, c.h), Target::Prepare(Prep::Item(i)));
    }

    fn join_row(&mut self, p: &mut Painter, s: &mut State, i: usize, r: Rect) {
        let flag = self.worked.flags.iter().find(|f| f.at == i).cloned();
        let c = self.worked.joins.get(i).cloned().flatten();
        let mid = r.y + r.h * 0.5;
        p.rect(r.x + 40.0, r.y, 2.0, r.h, 1.0, c.as_ref().map_or(theme::BORDER, |c| fade(chem::colour(c.score), 0x90)));
        let sz = (r.h - 6.0).clamp(32.0, 44.0);
        let plus = Rect::new(r.x + 41.0 - sz * 0.5, mid - sz * 0.5, sz, sz);
        chip(p, s, plus, "+", self.gap == Some(i + 1), Prep::Gap(i + 1));
        let fig = Rect::new(r.x + 68.0, mid - 11.0, 36.0, 22.0);
        figure(p, fig, c.as_ref().map(|c| c.score));
        let fix = Rect::new(r.x + r.w - 76.0, mid - sz * 0.5, 72.0, sz);
        let room = fix.x - fig.x - fig.w - 14.0;
        let (line, plan) = c.as_ref().map_or_else(
            || ("waiting for both songs' maps".to_string(), String::new()),
            |c| {
                let why = c.reasons.iter().take(3).cloned().collect::<Vec<_>>().join(" / ");
                (
                    why,
                    format!(
                        "{} over {} bars, bar {} into bar {}",
                        c.join.style.name(),
                        c.join.bars,
                        c.join.out_bar,
                        c.join.in_bar
                    ),
                )
            },
        );
        // A weak join says what is wrong in its place, in amber, and FIX opens songs that would mend it.
        let line = self.step_words(i).unwrap_or(line);
        let (line, ink) = flag.as_ref().map_or((line, DIM), |f| (f.what.clone(), AMBER));
        p.text_in(fig.x + fig.w + 10.0, mid - 2.0, room, Style { colour: ink, ..SOFT }, &line);
        p.text_in(fig.x + fig.w + 10.0, mid + 12.0, room, Style { colour: TEXT, ..SOFT }, &plan);
        if flag.is_some() {
            p.rect(r.x + 40.0, r.y + 4.0, 2.0, r.h - 8.0, 1.0, AMBER);
            p.outlined(fix.x, fix.y, fix.w, fix.h, fix.h * 0.5, fade(AMBER, 0x30), 1.0, AMBER);
            theme::centred(p, fix, Style { colour: AMBER, ..LABEL }, "FIX");
            hit(s, fix, Target::Prepare(Prep::Fix(i)));
        } else if let Some(c) = &c {
            let (word, ink) = sets::fits(c.score);
            p.outlined(fix.x, fix.y + 6.0, fix.w, fix.h - 12.0, (fix.h - 12.0) * 0.5, fade(ink, 0x24), 1.0, ink);
            theme::centred(p, fix, Style { colour: ink, ..LABEL }, word);
        }
        hit(s, Rect::new(fig.x, r.y, fix.x - fig.x - 4.0, r.h), Target::Prepare(Prep::Join(i)));
    }

    fn inspector(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 0.0, theme::PANEL);
        p.rect(r.x, r.y, 1.0, r.h, 0.0, theme::SEPARATOR);
        self.areas[2] = r;
        hit(s, r, Target::Prepare(Prep::Sheet));
        let inner = Rect::new(r.x + 14.0, r.y + 12.0, r.w - 28.0, r.h - 24.0);
        if !self.fronts().is_empty() {
            self.panel(p, s, inner);
        } else if self.pool.is_empty() {
            empty(
                p,
                inner,
                "No songs mapped yet",
                "Songs are mapped in the background; their parts show here as each is done.",
            );
        } else {
            empty(p, inner, "Pick a song", "Its map opens here: its parts, its singing, where to mix in and out.");
        }
    }

    fn sheet_over(&mut self, p: &mut Painter, s: &mut State, sh: Rect, whole: Rect) {
        p.rect(whole.x, sh.y, whole.w, sh.h, 0.0, fade(rgb(0x000000), 0x50));
        let side = sh.h >= whole.h - 60.0;
        p.glass(sh.x, sh.y, sh.w, sh.h + if side { 0.0 } else { 20.0 }, 18.0, fade(theme::PANEL, 0xe8), 0, 1.0);
        let close = Rect::new(sh.x + sh.w - 56.0, sh.y + 8.0, 48.0, 44.0);
        self.areas[2] = sh;
        hit(s, sh, Target::Prepare(Prep::Sheet));
        if !side {
            p.rect(sh.x + sh.w * 0.5 - 20.0, sh.y + 8.0, 40.0, 4.0, 2.0, theme::BORDER);
        }
        let inner = Rect::new(sh.x + 16.0, sh.y + 20.0, sh.w - 32.0, sh.h - 28.0);
        self.panel(p, s, inner);
        chip(p, s, close, "CLOSE", false, Prep::CloseSheet);
    }

    fn song_map(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(path) = self.picked.clone() else { return };
        let row = self.picked_entry(s);
        let (title, artist) =
            row.map(|i| (s.entries[i].title.to_string(), s.entries[i].artist.to_string())).unwrap_or_default();
        p.text_in(r.x, r.y + 16.0, r.w - 70.0, BIG, &title);
        p.text_in(r.x, r.y + 34.0, r.w - 70.0, SOFT, &artist);
        let bh = if r.w < WIDE { 44.0 } else { 30.0 };
        let Some(m) = map::get(std::path::Path::new(&path)) else {
            empty(p, Rect::new(r.x, r.y + 48.0, r.w, 120.0), "Not mapped yet", "Its parts show once it is mapped.");
            chips(
                p,
                s,
                r.x,
                r.y + 170.0,
                bh,
                &[
                    ("MAP THIS SONG NOW", false, Prep::MapNow),
                    ("EDIT TRACK", false, Prep::Track(Tk::Open)),
                    ("ADD TO SET", false, Prep::AddPicked),
                ],
            );
            return;
        };
        let strip_h = (r.h * 0.34).clamp(110.0, 220.0);
        let g = Rect::new(r.x, r.y + 50.0, r.w, strip_h);
        self.strip(p, s, &m, g);
        let mut y = g.y + g.h + 30.0;
        let items = [
            ("EDIT TRACK", true, Prep::Track(Tk::Open)),
            ("ADD TO SET", false, Prep::AddPicked),
            ("MAP AGAIN", false, Prep::MapAgain),
        ];
        chips(p, s, r.x, y - 4.0, bh, &items);
        y += bh + 14.0;
        let v = &m.voice;
        let measured = matches!(v.from, VoiceFrom::Network);
        let delivery = match v.delivery {
            Delivery::Sung => "sung",
            Delivery::Rapped => "rapped",
            Delivery::Spoken => "spoken",
            Delivery::None => "no voice",
        };
        let lines = [
            ("KEY", format!("{}   neighbours {}", key_words(m.key), m.key.map_or("-".into(), neighbours))),
            (
                "TEMPO",
                format!(
                    "{:.1} BPM   {} bars   {:.0}:{:02.0}",
                    m.bpm,
                    m.bars.len(),
                    (m.duration / 60.0).floor(),
                    m.duration % 60.0
                ),
            ),
            ("LOUDNESS", m.loudness.map_or("-".into(), |l| format!("{l:.1} LUFS   energy {} of 100", m.energy))),
            ("VOICE", format!("{} register, {} tone, {delivery}, {}% sung", v.register(), v.tone(), v.share)),
            ("MEASURED", if measured { "by the vocal network".into() } else { "guessed from the mix".into() }),
            ("MOOD", format!("bright {}   dynamic {}   dense {}", m.mood.bright, m.mood.dynamic, m.mood.dense)),
        ];
        for (label, text) in lines {
            if y > r.y + r.h - 4.0 {
                break;
            }
            p.text(r.x, y, LABEL, label);
            let st = if label == "MEASURED" && !measured { Style { colour: AMBER, ..BODY } } else { BODY };
            p.text_in(r.x + 80.0, y, r.w - 80.0, st, &text);
            y += 20.0;
        }
    }

    /// The whole song from left to right: energy per bar as height in its section's colour, the singing as a
    /// line, places to mix in and out at the edges, loops beneath with their rating.
    fn strip(&mut self, p: &mut Painter, s: &mut State, m: &SongMap, g: Rect) {
        p.rect(g.x, g.y, g.w, g.h, 6.0, theme::WELL);
        let n = m.bars.len().max(1) as f32;
        let bw = g.w / n;
        let body = Rect::new(g.x, g.y + 16.0, g.w, g.h - 30.0);
        for (k, sec) in m.sections.iter().enumerate() {
            let x = g.x + sec.bar as f32 / n * g.w;
            let w = sec.bars as f32 * bw;
            let alpha = 0x40 + u32::from(sec.sure.min(100)) * 0xbf / 100;
            let c = colour(sec.kind);
            for b in sec.bar..(sec.bar + sec.bars).min(m.bars.len() as u32) {
                let e = f32::from(m.bars[b as usize].level.max(4)) / 100.0;
                let h = body.h * e;
                p.rect(g.x + b as f32 * bw, body.y + body.h - h, (bw - 0.5).max(0.6), h, 0.0, fade(c, alpha));
            }
            let label = format!(
                "{}{}",
                sec.kind.name(),
                if sec.group > 0 { format!(" {}", (b'A' + (sec.group - 1) % 26) as char) } else { String::new() }
            );
            if w > p.text_width(LABEL, &label) + 6.0 {
                p.text(x + 3.0, g.y + 11.0, Style { colour: c, ..LABEL }, &label);
            }
            p.rect(x, g.y + 14.0, (w - 1.0).max(1.0), 2.0, 1.0, c);
            let part = Rect::new(x, g.y, w, g.h - 14.0);
            self.parts.push(part);
            hit(s, part, Target::Prepare(Prep::Part(k as u16)));
        }
        for (b, w) in m.bars.windows(2).enumerate() {
            let y0 = body.y + body.h * (1.0 - f32::from(w[0].vocal) / 100.0);
            let y1 = body.y + body.h * (1.0 - f32::from(w[1].vocal) / 100.0);
            let thick = 1.0 + f32::from(w[0].forward) / 40.0;
            if w[0].vocal > 8 || w[1].vocal > 8 {
                let x = g.x + (b as f32 + 0.5) * bw;
                p.line((x, y0), (x + bw, y1), thick, fade(rgb(0xffffff), 0x60 + u32::from(w[0].forward)));
            }
        }
        for d in &m.doors {
            let x = g.x + d.bar as f32 / n * g.w;
            let w = d.bars as f32 * bw;
            let c = if d.out { rgb(0xff9500) } else { rgb(0x30d158) };
            p.rect(x, body.y, w, 3.0, 1.0, c);
            let t = format!("{} {}", if d.out { "OUT" } else { "IN" }, d.bars);
            p.text(x + 2.0, body.y + 14.0, Style { colour: c, ..LABEL }, &t);
        }
        for l in &m.loops {
            let x = g.x + l.bar as f32 / n * g.w;
            let w = l.bars as f32 * bw;
            p.rect(x, g.y + g.h - 10.0, w, 4.0, 2.0, fade(rgb(0x40c8e0), 0x50 + u32::from(l.seam)));
            if w > 30.0 {
                p.text(x, g.y + g.h + 10.0, SOFT, &format!("loop {}", l.seam));
            }
        }
    }

    fn suggestions(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let g = self.gap.unwrap_or(0);
        p.text(r.x, r.y + 16.0, HEAD, &format!("For place {}", g + 1));
        // The line is cut into its two sentences when it does not fit beside the close button.
        let says = ["Ranked by chemistry with the songs either side.", "Search above for any other."];
        let one = says.join(" ");
        let lines: Vec<&str> = if p.text_width(SOFT, &one) <= r.w - 70.0 { vec![&one] } else { says.to_vec() };
        for (k, l) in lines.iter().enumerate() {
            p.text_in(r.x, r.y + 34.0 + 16.0 * k as f32, r.w - 70.0, SOFT, l);
        }
        let down = 16.0 * (lines.len() - 1) as f32;
        let bh = if r.w < WIDE { 44.0 } else { 30.0 };
        chips(p, s, r.x, r.y + 44.0 + down, bh, &[("BRIDGE HERE", false, Prep::Bridge)]);
        let top = r.y + 52.0 + bh + down;
        let rh = if r.w < 600.0 { 60.0 } else { 52.0 };
        if self.offers.is_empty() {
            return empty(p, Rect::new(r.x, top, r.w, 120.0), "Nothing to offer yet", "Suggestions need mapped songs.");
        }
        let settle = self.changed.map_or(1.0, |t| ease(crate::clock::elapsed(t).as_secs_f32() / SETTLE.as_secs_f32()));
        let a = (0x60 as f32 + 0x9f as f32 * settle) as u32;
        // Scrolled no further than the last offer showing at the foot.
        self.scroll[2] = self.scroll[2].min((self.offers.len() as f32 * rh - (r.y + r.h - top)).max(0.0));
        let first = (self.scroll[2] / rh) as usize;
        for k in first..self.offers.len() {
            let y = top + (k - first) as f32 * rh;
            if y + rh > r.y + r.h {
                break;
            }
            let (i, c) = &self.offers[k];
            let pk = &self.pool[*i];
            let b = Rect::new(r.x, y, r.w, rh - 6.0);
            p.rect(b.x, b.y, b.w, b.h, 8.0, fade(theme::RAISED, a));
            figure(p, Rect::new(b.x + 8.0, b.y + (b.h - 22.0) * 0.5, 36.0, 22.0), Some(c.score));
            p.text_in(b.x + 54.0, b.y + 20.0, b.w - 64.0, BODY, &format!("{} - {}", pk.song.artist, pk.song.title));
            p.text_in(
                b.x + 54.0,
                b.y + 36.0,
                b.w - 64.0,
                SOFT,
                &c.reasons.iter().take(2).cloned().collect::<Vec<_>>().join(" / "),
            );
            hit(s, b, Target::Prepare(Prep::Offer(k)));
        }
    }

    fn join_editor(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let i = self.join.unwrap_or(0);
        let Some(c) = self.worked.joins.get(i).cloned().flatten() else {
            return empty(p, r, "This join waits", "Both songs need their maps before the way across can be planned.");
        };
        p.text(r.x, r.y + 16.0, HEAD, &format!("From song {} to song {}", i + 1, i + 2));
        let mut y = r.y + 30.0;
        for why in c.reasons.iter().take(4) {
            y += 16.0;
            p.text_in(r.x, y, r.w, SOFT, why);
        }
        y += 14.0;
        let bh = if r.w < WIDE { 44.0 } else { 28.0 };
        let mut x = r.x;
        for (n, w) in WAYS.iter().enumerate() {
            let label = w.name().to_uppercase();
            let wd = p.text_width(LABEL, &label) + 22.0;
            if x + wd > r.x + r.w {
                x = r.x;
                y += bh + 6.0;
            }
            x = chips(p, s, x, y, bh, &[(&label, c.join.style == *w, Prep::Way(n as u8))]);
        }
        y += bh + 10.0;
        let end = chips(p, s, r.x, y, bh, &[("-", false, Prep::Bars(-1))]);
        p.text(end + 4.0, y + bh * 0.5 + 4.0, BODY, &format!("{} bars", c.join.bars));
        chips(p, s, end + 70.0, y, bh, &[("+", false, Prep::Bars(1))]);
        y += bh + 16.0;
        let st = self.set().cloned();
        let maps: Vec<Option<Arc<SongMap>>> = [i, i + 1]
            .iter()
            .map(|&k| st.as_ref().and_then(|x| x.songs.get(k)).and_then(|x| map::get(std::path::Path::new(&x.path))))
            .collect();
        for (k, m) in maps.iter().enumerate() {
            let Some(m) = m else { continue };
            let g = Rect::new(r.x, y, r.w, 40.0);
            p.text(r.x, y - 4.0, LABEL, if k == 0 { "LEAVE AT" } else { "COME IN AT" });
            p.rect(g.x, g.y, g.w, g.h, 4.0, theme::WELL);
            let n = m.bars.len().max(1) as f32;
            for sec in &m.sections {
                p.rect(
                    g.x + sec.bar as f32 / n * g.w,
                    g.y + 26.0,
                    (sec.bars as f32 / n * g.w - 1.0).max(1.0),
                    14.0,
                    2.0,
                    fade(colour(sec.kind), 0xb0),
                );
            }
            let chosen = if k == 0 { c.join.out_bar } else { c.join.in_bar };
            for d in m.doors.iter().filter(|d| d.out == (k == 0)) {
                let b = Rect::new(g.x + d.bar as f32 / n * g.w, g.y, (d.bars as f32 / n * g.w).max(22.0), 24.0);
                let on = d.bar == chosen;
                p.rect(b.x, b.y + 2.0, b.w - 1.0, b.h - 4.0, 4.0, if on { ACCENT } else { theme::RAISED });
                let t = if k == 0 { Prep::Exit(d.bar as u16) } else { Prep::Entry(d.bar as u16) };
                hit(s, Rect::new(b.x, b.y - 10.0, b.w, b.h + 20.0), Target::Prepare(t));
            }
            y += 64.0;
        }
    }
}

fn empty(p: &mut Painter, r: Rect, title: &str, say: &str) {
    let cy = r.y + (r.h * 0.4).min(140.0);
    let tw = p.text_width(HEAD, title);
    p.text(r.x + (r.w - tw) * 0.5, cy, HEAD, title);
    let sw = p.text_width(SOFT, say).min(r.w - 24.0);
    p.text_in(r.x + (r.w - sw) * 0.5, cy + 20.0, r.w - 24.0, SOFT, say);
}

/// A made-up map for pictures and tests: song `i` of a library, its key, tempo, energy, parts and voice varied.
#[cfg(test)]
pub fn made_map(i: usize) -> SongMap {
    use djsugar_engine::songmap::{Bar, Door, Loop, Section};
    let bpm = [92.0, 100.0, 118.0, 122.0, 124.0, 126.0, 128.0, 140.0][i % 8];
    let key = MusicKey { tonic: ((i * 7) % 12) as u8, minor: i % 3 != 0 };
    let mut m = SongMap::guess(bpm, Some(key), 180.0 + (i % 5) as f64 * 20.0);
    m.guessed = false;
    m.energy = (30 + (i * 37) % 65) as u8;
    m.loudness = Some(-11.0 + (i % 4) as f32);
    let plan: [(PhraseKind, u32, u8); 8] = [
        (PhraseKind::Intro, 8, 0),
        (PhraseKind::Verse, 16, 70),
        (PhraseKind::Build, 8, 50),
        (PhraseKind::Chorus, 16, 90),
        (PhraseKind::Breakdown, 8, 20),
        (PhraseKind::Drop, 16, 40 * (i % 2) as u8),
        (PhraseKind::Chorus, 16, 85),
        (PhraseKind::Outro, 8, 0),
    ];
    let bar_s = 240.0 / f64::from(bpm);
    let mut at = 0;
    for (n, &(kind, bars, vocal)) in plan.iter().enumerate() {
        let level: u8 = match kind {
            PhraseKind::Intro | PhraseKind::Outro => 35,
            PhraseKind::Breakdown => 30,
            PhraseKind::Build => 60,
            PhraseKind::Drop => 95,
            _ => 70,
        };
        for b in 0..bars {
            let v = if vocal > 0 { vocal.saturating_sub(((b * 13 + i as u32) % 25) as u8) } else { 0 };
            let start = f64::from(at + b) * bar_s;
            let lift = if kind == PhraseKind::Build { (b * 4) as u8 } else { 0 };
            m.bars.push(Bar { start, level: level + lift, energy: 5, vocal: v, forward: v / 2 + 20, ..Bar::default() });
        }
        let group = if kind == PhraseKind::Chorus { 1 } else { 0 };
        let (start, end) = (f64::from(at) * bar_s, f64::from(at + bars) * bar_s);
        let sure = 50 + ((n * 17 + i) % 50) as u8;
        m.sections.push(Section { bar: at, bars, start, end, kind, sure, group, energy: level / 10, vocal });
        at += bars;
    }
    m.doors = vec![Door { bar: 0, bars: 8, out: false, voice: 0 }, Door { bar: at - 8, bars: 8, out: true, voice: 0 }];
    m.loops =
        vec![Loop { bar: 40, bars: 8, seam: 80, sung: false }, Loop { bar: at - 8, bars: 8, seam: 92, sung: false }];
    m.voice.from = if i % 4 == 0 { VoiceFrom::Guess } else { VoiceFrom::Network };
    m.voice.share = (40 + i % 50) as u8;
    m.voice.delivery = if i % 5 == 1 { Delivery::Rapped } else { Delivery::Sung };
    m.voice.centre = 60 + (i % 12) as u8;
    m.voice.bright = (i * 23 % 100) as u8;
    m.mood.bright = (i * 31 % 100) as u8;
    m.mood.dynamic = (i * 11 % 100) as u8;
    m.mood.dense = (i * 47 % 100) as u8;
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library;

    #[test]
    fn the_section_pill_glides_and_lands() {
        assert_eq!(tab_glide(None, 2.0, 0.5), None, "from home it just lights");
        assert_eq!(tab_glide(Some(2.0), 2.0, 0.5), None);
        let (start, s0) = tab_glide(Some(0.0), 3.0, 0.0).expect("glides");
        assert!(start.abs() < 1e-6 && s0.abs() < 1e-6);
        let (end, s1) = tab_glide(Some(0.0), 3.0, 1.0).expect("glides");
        assert!((end - 3.0).abs() < 1e-6 && s1.abs() < 1e-5, "it lands unstretched");
        let (mid, s) = tab_glide(Some(0.0), 3.0, 0.4).expect("glides");
        assert!(mid > 1.5 && s > 0.5, "it is well on the way and stretched midway");
    }

    const SHAPES: [(f32, f32); 6] = [
        (1920.0, 1080.0),
        (2560.0, 1440.0),
        (3440.0, 1440.0),
        (1366.0, 768.0),
        (2316.0 / 2.6, 1080.0 / 2.6),
        (800.0, 600.0),
    ];

    pub(super) fn state(n: usize, w: f32, h: f32) -> (State, Painter) {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.entries.clear();
        for i in 0..n {
            let path = std::path::PathBuf::from(format!("/nowhere/prep{i}.mp3"));
            map::put(&path, made_map(i));
            s.entries.push(library::file(path, &format!("Song {i}"), &format!("Artist {}", i % 9), "Music"));
        }
        s.view = View::Prepare;
        // Tests start in the library, as a DJ does once past the home screen.
        s.prepare_press(Prep::Section(SONGS));
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        frame(&mut s, &mut p, w, h);
        (s, p)
    }

    pub(super) fn frame(s: &mut State, p: &mut Painter, w: f32, h: f32) {
        p.begin(1.0);
        crate::sugar::paint(p, s, w, h);
    }

    pub(super) fn spot(s: &State, t: Prep) -> (f32, f32) {
        let r = s
            .hits
            .iter()
            .rev()
            .find(|h| h.target == Target::Prepare(t))
            .unwrap_or_else(|| panic!("{t:?} laid out"))
            .rect;
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    pub(super) fn tap(s: &mut State, p: &mut Painter, t: Prep, (w, h): (f32, f32)) {
        let (x, y) = spot(s, t);
        s.pointer_down(9, x, y);
        s.pointer_up(9, y);
        frame(s, p, w, h);
    }

    #[test]
    fn the_mapped_count_reads_the_rows_listed() {
        let (mut s, mut p) = state(3, 1366.0, 768.0);
        // A song whose file came after the look, as an online song kept on the phone does: listed, then mapped.
        let path = std::path::PathBuf::from("/nowhere/prep-online-gap.m4a");
        s.entries.push(library::file(path, "Online song", "Someone", "Music"));
        frame(&mut s, &mut p, 1366.0, 768.0);
        assert_eq!(s.prepare.rows.len(), 4, "the song with a file is listed");
        assert_eq!(s.prepare.mapped, (3, 4), "the head counts the rows listed, the unmapped one among them");
    }

    fn songs(s: &State) -> Vec<String> {
        s.prepare.set().map(|x| x.songs.iter().map(|x| x.title.clone()).collect()).unwrap_or_default()
    }

    #[test]
    fn the_home_opens_each_part_by_its_card() {
        for (w, h) in SHAPES {
            let size = (w, h);
            let (mut s, mut p) = state(12, w, h);
            tap(&mut s, &mut p, Prep::Home, size);
            for n in [SONGS, SETS, MIX, INBOX] {
                let r = s.hits.iter().rev().find(|x| x.target == Target::Prepare(Prep::Card(n))).expect("a card").rect;
                assert!(r.w >= 48.0 && r.h >= 48.0, "{w}x{h}: card {n} is {r:?}");
                tap(&mut s, &mut p, Prep::Card(n), size);
                assert_eq!(s.prepare.section, n, "{w}x{h}");
                assert!(s.prepare.home.out);
                tap(&mut s, &mut p, Prep::Home, size);
                assert!(!s.prepare.home.out);
            }
            crate::clock::pass(Duration::from_secs(2));
            frame(&mut s, &mut p, w, h);
            assert!(!s.prepare.moving(), "{w}x{h}: a settled home draws nothing new");
        }
    }

    #[test]
    fn what_next_offers_three_songs_after_the_one_picked_and_a_tap_adds_one_there() {
        let size = (915.0, 412.0);
        let (mut s, mut p) = state(12, size.0, size.1);
        tap(&mut s, &mut p, Prep::Section(SETS), size);
        tap(&mut s, &mut p, Prep::NewSet, size);
        for n in 0..3 {
            s.prepare_press(Prep::Gap(n));
            s.prepare_press(Prep::Offer(0));
        }
        shut(&mut s, &mut p, size);
        s.prepare_press(Prep::Item(0));
        frame(&mut s, &mut p, size.0, size.1);
        shut(&mut s, &mut p, size);
        let next: Vec<_> = (s.hits.iter()).filter(|h| matches!(h.target, Target::Prepare(Prep::Next(_)))).collect();
        assert_eq!(next.len(), 3, "three songs offered");
        assert!(next.iter().all(|h| h.rect.h >= 48.0 - 0.01), "each a finger tall");
        let want = s.prepare.pool[s.prepare.next[0].0].song.title.clone();
        tap(&mut s, &mut p, Prep::Next(0), size);
        assert_eq!(songs(&s).len(), 4);
        assert_eq!(songs(&s)[1], want, "added after the song picked");
        assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Join(0))), "the join row is drawn");
    }

    /// Pictures of both sections with a set of five at the owner's shapes, for eyes; written to /tmp/prep/.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures_of_prepare() {
        let shapes = [("desk", 1920.0, 1080.0, 1.0), ("laptop", 1366.0, 768.0, 1.0)];
        let phones = [("side", 2316.0, 1080.0, 2.6), ("phone", 915.0, 412.0, 1.0), ("small", 800.0, 600.0, 1.0)];
        std::fs::create_dir_all("/tmp/prep").unwrap();
        // PREP_SHAPE=<name> draws only that shape.
        let only = std::env::var("PREP_SHAPE").ok();
        for (name, w, h, scale) in shapes.into_iter().chain(phones) {
            if only.as_deref().is_some_and(|o| o != name) {
                continue;
            }
            let size = (w / scale, h / scale);
            let (mut s, mut p) = state(40, size.0, size.1);
            tap(&mut s, &mut p, Prep::Home, size);
            // Past the cards' settling in.
            crate::clock::pass(Duration::from_millis(1500));
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-home"));
            tap(&mut s, &mut p, Prep::Section(SONGS), size);
            let row = s.prepare.rows[2];
            s.prepare_press(Prep::Row(row));
            frame(&mut s, &mut p, size.0, size.1);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-songs"));
            shut(&mut s, &mut p, size);
            tap(&mut s, &mut p, Prep::Section(SETS), size);
            tap(&mut s, &mut p, Prep::NewSet, size);
            // Pressed, not tapped: a short screen scrolls the gaps out of sight as the set grows.
            for n in 0..5 {
                s.prepare_press(Prep::Gap(n));
                s.prepare_press(Prep::Offer(0));
                frame(&mut s, &mut p, size.0, size.1);
            }
            shut(&mut s, &mut p, size);
            s.prepare.scroll[1] = 0.0;
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-sets"));
            s.prepare_press(Prep::Item(1));
            frame(&mut s, &mut p, size.0, size.1);
            shut(&mut s, &mut p, size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-sets-next"));
        }
    }

    /// A state with three made-up songs, mapped, and a ready mix built from a set of them, open in the editor.
    fn mixing(w: f32, h: f32) -> (State, Painter) {
        use crate::prepare::mix::tests::{Fake, beat, dir, made, pop};
        use crate::prepare::mix::{Clip, Move, SampleClip, Sound, build};
        let d = dir(&format!("view-{w}-{h}"));
        let mut fake = Fake::default();
        let picks = [
            made(&d, "Northern Lights", &pop(), &mut fake),
            made(&d, "Second Wind", &beat(), &mut fake),
            made(&d, "Late Train", &pop(), &mut fake),
        ];
        let (mut s, mut p) = state(0, w, h);
        for k in &picks {
            let path = std::path::PathBuf::from(&k.song.path);
            map::put(&path, (**k.map.as_ref().unwrap()).clone());
            s.entries.push(library::file(path, &k.song.title, "Test", "Music"));
        }
        let mut sets = Sets::default();
        let i = sets.new_set("Friday");
        for k in &picks {
            sets.add(i, k.song.clone(), None);
        }
        let (mix, reasons) = build::from_set(&sets.sets[i], &picks, build::SetOptions::default());
        let x = &mut s.prepare.mix;
        let m = x.mixes.add(mix);
        let lane = x.mixes.add_lane(m, "Effects");
        x.mixes.add_clip(m, lane, Clip::Effect(Move::FilterSweep.clip(12.0, 8.0)));
        let sample = SampleClip { sound: Sound::Kit(0, 1), at: 30.0, gain_db: -6.0, pitch: 0.0, every: 4.0, times: 8 };
        x.mixes.add_clip(m, lane, Clip::Sample(sample));
        x.mixes.add_marker(m, 16.0, "Drop");
        x.mixes.add_master(m, Move::EchoOut.clip(40.0, 4.0));
        s.prepare.sets = sets;
        let _ = reasons;
        tap(&mut s, &mut p, Prep::Section(MIX), (w, h));
        (s, p)
    }

    /// Pictures of the mix section: the list, the editor with a clip chosen and the export sheet; /tmp/prep/.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures_of_mixes() {
        let shapes = [("desk", 1920.0, 1080.0, 1.0), ("laptop", 1366.0, 768.0, 1.0)];
        let phones = [("side", 2316.0, 1080.0, 2.6), ("phone", 915.0, 412.0, 1.0), ("small", 800.0, 600.0, 1.0)];
        std::fs::create_dir_all("/tmp/prep").unwrap();
        let only = std::env::var("PREP_SHAPE").ok();
        for (name, w, h, scale) in shapes.into_iter().chain(phones) {
            if only.as_deref().is_some_and(|o| o != name) {
                continue;
            }
            let size = (w / scale, h / scale);
            let (mut s, mut p) = mixing(size.0, size.1);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-mixes"));
            s.prepare.mix_hold(Mx::Open(0), (size.0 * 0.6, size.1 * 0.3));
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-rowmenu"));
            tap(&mut s, &mut p, Prep::Mix(Mx::CloseMenu), size);
            tap(&mut s, &mut p, Prep::Mix(Mx::Open(0)), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-editor"));
            tap(&mut s, &mut p, Prep::Mix(Mx::Clip(0, 0)), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-clip"));
            let fx = u16::try_from(s.prepare.mix.mixes.mixes[0].lanes.len() - 1).unwrap();
            if !s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Mix(Mx::Clip(fx, 0)))) {
                let head = s.hits.iter().find(|h| h.target == Target::Prepare(Prep::Mix(Mx::Lane(0)))).unwrap().rect;
                let (x, y) = (head.x + head.w * 0.5, head.y + 12.0);
                s.pointer_down(3, x, y);
                s.pointer_move(3, x, y - 160.0);
                s.pointer_up(3, y - 160.0);
                shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-lanes"));
            }
            if s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Mix(Mx::Clip(fx, 0)))) {
                tap(&mut s, &mut p, Prep::Mix(Mx::Clip(fx, 0)), size);
                shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-fxclip"));
            }
            if s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Mix(Mx::Panel))) && s.prepare.mix_panel() {
                tap(&mut s, &mut p, Prep::Mix(Mx::Panel), size);
            }
            tap(&mut s, &mut p, Prep::Mix(Mx::Export), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-export"));
        }
    }

    /// Every control of the mix section is at least 24 points each way, at every shape, list and editor.
    #[test]
    fn the_mix_section_is_big_enough_to_touch_at_every_shape() {
        for (w, h) in SHAPES {
            let (mut s, mut p) = mixing(w, h);
            for step in [None, Some(Mx::Open(0)), Some(Mx::Clip(0, 0)), Some(Mx::Export)] {
                if let Some(m) = step {
                    tap(&mut s, &mut p, Prep::Mix(m), (w, h));
                }
                for hh in s.hits.iter() {
                    if let Target::Prepare(Prep::Mix(m)) = hh.target
                        && !matches!(
                            m,
                            Mx::Clip(..) | Mx::Lane(_) | Mx::Timeline | Mx::List | Mx::Sheet | Mx::CloseMenu
                        )
                    {
                        assert!(hh.rect.w >= 23.9 && hh.rect.h >= 23.9, "{w}x{h} {step:?}: {m:?} is {:?}", hh.rect);
                    }
                }
            }
            assert!(s.prepare.mix.mixes.mixes.len() == 1);
        }
    }

    /// Zoomed far out, a chosen effect clip too narrow for a finger offers no automation area of its own.
    #[test]
    fn a_narrow_effect_clip_has_no_automation_area_under_a_finger() {
        let size = (1366.0, 768.0);
        let (mut s, mut p) = mixing(size.0, size.1);
        tap(&mut s, &mut p, Prep::Mix(Mx::Open(0)), size);
        let fx = s.prepare.mix.mixes.mixes[0].lanes.len() - 1;
        let short = crate::prepare::mix::Clip::Effect(crate::prepare::mix::Move::FilterSweep.clip(4.0, 2.0));
        s.prepare.mix.mixes.add_clip(0, fx, short);
        frame(&mut s, &mut p, size.0, size.1);
        let fx = u16::try_from(fx).unwrap();
        let c = u16::try_from(s.prepare.mix.mixes.mixes[0].lanes[usize::from(fx)].clips.len() - 1).unwrap();
        tap(&mut s, &mut p, Prep::Mix(Mx::Clip(fx, c)), size);
        for _ in 0..12 {
            tap(&mut s, &mut p, Prep::Mix(Mx::Zoom(-1)), size);
        }
        for h in s.hits.iter() {
            if let Target::Prepare(Prep::Mix(Mx::Curve(l, _))) = h.target
                && l == fx
            {
                assert!(h.rect.w >= 23.9, "the automation area is {:?}", h.rect);
            }
        }
    }

    /// On the lying phone the lanes that do not fit are reached by dragging the lanes up.
    #[test]
    fn every_lane_is_reached_on_the_lying_phone() {
        let size = (2316.0 / 2.6, 1080.0 / 2.6);
        let (mut s, mut p) = mixing(size.0, size.1);
        tap(&mut s, &mut p, Prep::Mix(Mx::Open(0)), size);
        let last = u16::try_from(s.prepare.mix.mixes.mixes[0].lanes.len() - 1).unwrap();
        let shown = |s: &State| s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Mix(Mx::Lane(last))));
        let (x, y) = spot(&s, Prep::Mix(Mx::Lane(0)));
        s.pointer_down(3, x, y);
        for k in 1..=8 {
            s.pointer_move(3, x, y - 160.0 * k as f32 / 8.0);
        }
        s.pointer_up(3, y - 160.0);
        frame(&mut s, &mut p, size.0, size.1);
        assert!(shown(&s), "the last lane is on screen after dragging the lanes up");
        let (x, y) = spot(&s, Prep::Mix(Mx::Lane(last)));
        s.pointer_down(3, x, y);
        for k in 1..=8 {
            s.pointer_move(3, x, y + 160.0 * k as f32 / 8.0);
        }
        s.pointer_up(3, y + 160.0);
        frame(&mut s, &mut p, size.0, size.1);
        assert!(
            s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Mix(Mx::Clip(0, 0)))),
            "the first lane is back after dragging down"
        );
    }

    /// A clip dragged a bar on is moved as one step to undo; Ctrl and the wheel zoom the timeline.
    #[test]
    fn a_clip_drags_and_the_timeline_zooms() {
        let size = (1366.0, 768.0);
        let (mut s, mut p) = mixing(size.0, size.1);
        tap(&mut s, &mut p, Prep::Mix(Mx::Open(0)), size);
        let before = s.prepare.mix.mixes.mixes[0].lanes[0].clips[0].at();
        let (x, y) = spot(&s, Prep::Mix(Mx::Clip(0, 0)));
        let zoom = s.prepare.mix.zoom_now();
        s.pointer_down(3, x, y);
        for k in 1..=8 {
            s.pointer_move(3, x + zoom * 2.0 * k as f32 / 8.0, y);
        }
        s.pointer_up(3, y);
        frame(&mut s, &mut p, size.0, size.1);
        // A clip moved goes to the end of its lane's list.
        let after = s.prepare.mix.mixes.mixes[0].lanes[0].clips.last().unwrap().at();
        assert!((after - before - 2.0).abs() < 0.3, "moved from {before} to {after}");
        tap(&mut s, &mut p, Prep::Mix(Mx::Undo), size);
        assert!((s.prepare.mix.mixes.mixes[0].lanes[0].clips[0].at() - before).abs() < 1e-9, "undone");
        let (x, y) = spot(&s, Prep::Mix(Mx::Timeline));
        s.wheel_mods.ctrl = true;
        s.wheel(x, y, 120.0);
        assert!(s.prepare.mix.zoom_now() > zoom * 1.5, "Ctrl and the wheel zoom");
    }

    /// Frames until `until`, blocked on the running export's own signal between them: the job runs on a nice'd
    /// thread, so on a loaded machine it may take minutes of wall clock while doing no more work. The bound is
    /// only there so a job that never finishes fails the test instead of hanging it.
    fn wait(s: &mut State, p: &mut Painter, size: (f32, f32), until: impl Fn(&State) -> bool) {
        const MOST: std::time::Duration = std::time::Duration::from_secs(600);
        let t0 = std::time::Instant::now();
        while !until(s) {
            assert!(t0.elapsed() < MOST, "no result in {MOST:?}");
            match s.prepare.mix.running() {
                Some(job) => assert!(job.wait(MOST), "the job said nothing in {MOST:?}"),
                None => std::thread::sleep(std::time::Duration::from_millis(5)),
            }
            frame(s, p, size.0, size.1);
        }
    }

    /// The export sheet writes the file where it was asked, says where and how big, cancels, and shows the
    /// model's own sentence when it cannot write; a preview is rendered and handed to a deck.
    #[test]
    fn a_mix_exports_cancels_says_its_errors_and_previews() {
        let size = (1366.0, 768.0);
        let (mut s, mut p) = mixing(size.0, size.1);
        tap(&mut s, &mut p, Prep::Mix(Mx::Open(0)), size);
        s.prepare.mix.play_head = 60.0;
        tap(&mut s, &mut p, Prep::Mix(Mx::Export), size);
        let out = std::env::temp_dir().join(format!("djsugar-mixview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        s.prepare.mix.sheet_dir(out.clone());
        tap(&mut s, &mut p, Prep::Mix(Mx::Format(0)), size);
        tap(&mut s, &mut p, Prep::Mix(Mx::Whole(2)), size);
        tap(&mut s, &mut p, Prep::Mix(Mx::Go), size);
        wait(&mut s, &mut p, size, |s| s.prepare.mix.said().is_some());
        let said = s.prepare.mix.said().unwrap();
        let made: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().map(|e| e.path()).collect();
        assert!(said.as_ref().is_ok_and(|w| w.contains("Saved") && (w.contains("KB") || w.contains("MB"))), "{said:?}");
        assert!(made.iter().any(|f| f.extension().is_some_and(|e| e == "wav")), "{made:?}");
        // Cancelled at once, nothing is left behind.
        tap(&mut s, &mut p, Prep::Mix(Mx::Whole(0)), size);
        tap(&mut s, &mut p, Prep::Mix(Mx::Exists(1)), size);
        tap(&mut s, &mut p, Prep::Mix(Mx::Go), size);
        tap(&mut s, &mut p, Prep::Mix(Mx::Cancel), size);
        wait(&mut s, &mut p, size, |s| s.prepare.mix.said().is_some());
        assert_eq!(s.prepare.mix.said(), Some(Err("cancelled".into())));
        // A folder that is a file: the model's sentence, shown as it is.
        let file = out.join("a file");
        std::fs::write(&file, b"x").unwrap();
        s.prepare.mix.sheet_dir(file.join("inside"));
        tap(&mut s, &mut p, Prep::Mix(Mx::Go), size);
        wait(&mut s, &mut p, size, |s| s.prepare.mix.said().is_some());
        let e = s.prepare.mix.said().unwrap().unwrap_err();
        assert!(e.starts_with("cannot make the folder"), "{e}");
        tap(&mut s, &mut p, Prep::Mix(Mx::CloseSheet), size);
        tap(&mut s, &mut p, Prep::Mix(Mx::Preview), size);
        wait(&mut s, &mut p, size, |s| !s.prepare.mix.previewing());
        assert!(s.decks.iter().any(|d| d.loading || d.loaded.is_some()), "the preview went to a deck");
        let _ = std::fs::remove_dir_all(&out);
        let kept = crate::prepare::mix::export::preview_dir();
        assert!(kept.starts_with(std::env::temp_dir()), "a test keeps its preview out of the real cache");
        let _ = std::fs::remove_dir_all(kept.parent().unwrap());
    }

    fn shut(s: &mut State, p: &mut Painter, size: (f32, f32)) {
        if s.hits.iter().any(|h| h.target == Target::Prepare(Prep::CloseSheet)) {
            tap(s, p, Prep::CloseSheet, size);
        }
    }

    pub(super) fn shoot(s: &mut State, p: &mut Painter, (w, h, scale): (f32, f32, f32), name: &str) {
        let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
        s.tick();
        p.begin(scale);
        crate::sugar::paint(p, s, w / scale, h / scale);
        let ground = p.ground();
        r.render(p, ground);
        r.read(|px| {
            let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
            for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                for b in row[..px.width as usize * 4].chunks(4) {
                    out.extend_from_slice(&[b[2], b[1], b[0]]);
                }
            }
            std::fs::write(format!("/tmp/prep/{name}.ppm"), out).unwrap();
        });
    }

    #[test]
    fn the_inbox_walks_each_song_with_its_tool_and_every_control_is_a_finger_wide() {
        for (w, h) in SHAPES {
            let (mut s, mut p) = state(6, w, h);
            // Two songs not mapped, none with cues: the Inbox has work at every shape.
            s.entries.push(library::file("/nowhere/inbox-new.mp3".into(), "New one", "Someone", "Music"));
            frame(&mut s, &mut p, w, h);
            tap(&mut s, &mut p, Prep::Section(INBOX), (w, h));
            assert!(s.prepare.inbox_counts().iter().sum::<usize>() > 0, "work found at {w}x{h}");
            tap(&mut s, &mut p, Prep::Inbox(Ib::FixNext), (w, h));
            assert!(s.hits.iter().any(|x| x.target == Target::Prepare(Prep::Inbox(Ib::Tool(0)))), "a tool open");
            for x in s.hits.iter().filter(|x| matches!(x.target, Target::Prepare(Prep::Inbox(_)))) {
                // The head is 44 high on a desk, where a mouse points.
                let least = if x.target == Target::Prepare(Prep::Inbox(Ib::Jobs)) && w >= WIDE { 43.5 } else { 47.5 };
                assert!(
                    x.rect.h >= least && x.rect.w >= 47.5,
                    "{:?} is {}x{} at {w}x{h}",
                    x.target,
                    x.rect.w,
                    x.rect.h
                );
            }
            let before = s.prepare.walking();
            tap(&mut s, &mut p, Prep::Inbox(Ib::Skip), (w, h));
            assert_ne!(s.prepare.walking(), before, "skip goes on to the next song");
            tap(&mut s, &mut p, Prep::Inbox(Ib::Close), (w, h));
            tap(&mut s, &mut p, Prep::Inbox(Ib::Jobs), (w, h));
            assert!(s.hits.iter().any(|x| x.target == Target::Prepare(Prep::Inbox(Ib::MapAll))), "the jobs sheet");
        }
    }

    /// Pictures of the Inbox, Fix next, Auto-fix and the jobs sheet at the owner's shapes; written to /tmp/prep/.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures_of_the_inbox() {
        let shapes = [("desk", 1920.0, 1080.0, 1.0), ("side", 2316.0, 1080.0, 2.6)];
        std::fs::create_dir_all("/tmp/prep").unwrap();
        for (name, w, h, scale) in shapes {
            let size = (w / scale, h / scale);
            let (mut s, mut p) = state(30, size.0, size.1);
            for i in 0..5 {
                s.entries.push(library::file(
                    format!("/nowhere/inbox-pic{i}.mp3").into(),
                    &format!("New {i}"),
                    "",
                    "Music",
                ));
            }
            frame(&mut s, &mut p, size.0, size.1);
            tap(&mut s, &mut p, Prep::Section(INBOX), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-inbox"));
            tap(&mut s, &mut p, Prep::Inbox(Ib::FixNext), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-inbox-fix"));
            tap(&mut s, &mut p, Prep::Inbox(Ib::Close), size);
            tap(&mut s, &mut p, Prep::Inbox(Ib::AutoFix), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-inbox-auto"));
            tap(&mut s, &mut p, Prep::Inbox(Ib::Close), size);
            let card = s.hits.iter().find_map(|x| match x.target {
                Target::Prepare(Prep::Inbox(Ib::Card(k))) => Some(k),
                _ => None,
            });
            tap(&mut s, &mut p, Prep::Inbox(Ib::Card(card.expect("a card"))), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-inbox-group"));
            tap(&mut s, &mut p, Prep::Inbox(Ib::Jobs), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-inbox-jobs"));
        }
    }

    #[test]
    fn the_panes_cover_the_area_exactly_at_every_shape() {
        for (w, h) in SHAPES {
            for section in [SONGS, SETS] {
                for sheet in [false, true] {
                    let r = Rect::new(0.0, 52.0, w, h - 52.0);
                    let pn = layout(r, section, sheet);
                    assert_eq!((pn.head.x, pn.head.y, pn.head.w), (r.x, r.y, r.w));
                    let mut x = r.x;
                    for c in pn.cols {
                        assert!((c.x - x).abs() < 0.01 && c.w >= 0.0, "{w}x{h}: {:?}", pn.cols);
                        assert_eq!((c.y, c.h), (pn.head.y + pn.head.h, r.h - pn.head.h));
                        x += c.w;
                    }
                    assert!((x - (r.x + r.w)).abs() < 0.01, "{w}x{h} columns end at {x}");
                    if let Some(sh) = pn.sheet {
                        assert!(sh.x >= r.x && sh.x + sh.w <= r.x + r.w + 0.01 && sh.y + sh.h <= r.y + r.h + 0.01);
                    }
                    assert_eq!(pn.sheet.is_some(), sheet && w < WIDE);
                }
            }
        }
    }

    #[test]
    fn the_mode_switch_opens_prepare_and_a_picked_song_shows_its_parts() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = state(40, size.0, size.1);
        s.view = View::Dj;
        frame(&mut s, &mut p, size.0, size.1);
        let r = s.hits.iter().find(|h| h.target == Target::View(View::Prepare)).expect("the mode switch").rect;
        s.pointer_down(1, r.x + 4.0, r.y + 4.0);
        s.pointer_up(1, r.y + 4.0);
        frame(&mut s, &mut p, size.0, size.1);
        assert_eq!(s.view, View::Prepare);
        let row = s.prepare.rows[3];
        s.prepare_press(Prep::Row(row));
        frame(&mut s, &mut p, size.0, size.1);
        assert_eq!(s.prepare.picked.as_deref(), Some("/nowhere/prep3.mp3"));
        let parts = s.hits.iter().filter(|h| matches!(h.target, Target::Prepare(Prep::Part(_)))).count();
        assert_eq!(parts, 8, "each section of the map can be touched");
        tap(&mut s, &mut p, Prep::Part(3), size);
        assert!(s.prepare.track.heard.is_some() || s.prep_load.is_some(), "the chorus is played, not named");
    }

    #[test]
    fn the_sets_and_the_offers_scroll_no_further_than_their_last_row() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = state(40, size.0, size.1);
        tap(&mut s, &mut p, Prep::Section(SETS), size);
        tap(&mut s, &mut p, Prep::NewSet, size);
        tap(&mut s, &mut p, Prep::Gap(0), size);
        assert!(!s.prepare.offers.is_empty());
        s.prepare.drag(Prep::Sets, 10.0, 10.0, (0.0, -5000.0));
        s.prepare.drag(Prep::Offer(0), 10.0, 10.0, (0.0, -50_000.0));
        frame(&mut s, &mut p, size.0, size.1);
        assert_eq!(s.prepare.scroll[0], 0.0, "one set fits: nothing to scroll");
        assert!(s.prepare.scroll[2] < 50_000.0 - 1.0, "the offers stop at their last");
    }

    #[test]
    fn a_set_is_built_planned_undone_and_played_by_touch() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = state(40, size.0, size.1);
        tap(&mut s, &mut p, Prep::Section(SETS), size);
        tap(&mut s, &mut p, Prep::NewSet, size);
        assert_eq!(s.prepare.sets.sets.len(), 1);
        tap(&mut s, &mut p, Prep::Gap(0), size);
        assert!(!s.prepare.offers.is_empty(), "an empty set is offered songs");
        tap(&mut s, &mut p, Prep::Offer(0), size);
        for n in 1..4 {
            tap(&mut s, &mut p, Prep::Gap(n), size);
            tap(&mut s, &mut p, Prep::Offer(0), size);
        }
        assert_eq!(songs(&s).len(), 4);
        let before = songs(&s);
        tap(&mut s, &mut p, Prep::Gap(2), size);
        let first = s.prepare.offers[0].0;
        tap(&mut s, &mut p, Prep::Offer(0), size);
        assert_eq!(songs(&s)[2], s.prepare.pool[first].song.title, "the offer goes in the gap");
        tap(&mut s, &mut p, Prep::Undo, size);
        assert_eq!(songs(&s), before);
        tap(&mut s, &mut p, Prep::Redo, size);
        assert_eq!(songs(&s).len(), 5);
        tap(&mut s, &mut p, Prep::Pin(1), size);
        assert!(s.prepare.set().unwrap().songs[1].pinned);
        tap(&mut s, &mut p, Prep::Remove(4), size);
        assert_eq!(songs(&s).len(), 4);
        tap(&mut s, &mut p, Prep::Join(0), size);
        tap(&mut s, &mut p, Prep::Way(1), size);
        let j = s.prepare.set().unwrap().songs[0].join.expect("planned");
        assert_eq!(j.style, Way::Cut);
        let bars = s.prepare.worked.joins[0].as_ref().unwrap().join.bars;
        tap(&mut s, &mut p, Prep::Bars(1), size);
        assert!(s.prepare.worked.joins[0].as_ref().unwrap().join.bars > bars);
        let pinned = songs(&s)[1].clone();
        tap(&mut s, &mut p, Prep::Order, size);
        assert_eq!(songs(&s)[1], pinned, "ordering keeps a pinned song in its place");
        tap(&mut s, &mut p, Prep::Fill, size);
        assert!(songs(&s).len() > 4, "filled toward the wished hour");
        let n = songs(&s).len();
        tap(&mut s, &mut p, Prep::Gap(1), size);
        tap(&mut s, &mut p, Prep::Bridge, size);
        assert!(songs(&s).len() >= n);
        let order = songs(&s);
        tap(&mut s, &mut p, Prep::Play, size);
        assert_eq!(s.view, View::Dj);
        let queued: Vec<String> = s
            .queue
            .iter()
            .map(|q| s.entries.iter().find(|e| crate::state::entry_key(e) == q.0).unwrap().title.to_string())
            .collect();
        assert_eq!(queued, order, "the automix list holds the set in order");
    }

    #[test]
    fn songs_are_dragged_in_and_moved_and_keys_work() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = state(30, size.0, size.1);
        tap(&mut s, &mut p, Prep::Section(SETS), size);
        tap(&mut s, &mut p, Prep::NewSet, size);
        for _ in 0..3 {
            s.prepare_press(Prep::Gap(0));
            s.prepare_press(Prep::Offer(0));
        }
        frame(&mut s, &mut p, size.0, size.1);
        let start = songs(&s);
        let (x, y) = spot(&s, Prep::Handle(0));
        let below = s.prepare.places[2];
        s.pointer_down(3, x, y);
        for k in 1..=10 {
            s.pointer_move(3, x, y + (below.y + below.h - y) * k as f32 / 10.0);
            frame(&mut s, &mut p, size.0, size.1);
        }
        s.pointer_up(3, below.y + below.h);
        frame(&mut s, &mut p, size.0, size.1);
        assert_eq!(songs(&s), vec![start[1].clone(), start[2].clone(), start[0].clone()]);
        s.key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(songs(&s), start, "Ctrl+Z undoes the move");
        s.key(Key::Char('z'), Mods { ctrl: true, shift: true, ..Mods::default() });
        assert_eq!(songs(&s)[2], start[0], "Ctrl+Shift+Z does it again");
        s.prepare.item = Some(0);
        s.key(Key::Delete, Mods::default());
        assert_eq!(songs(&s).len(), 2);
        s.prepare.section = SONGS;
        s.prepare.cursor = 0;
        s.key(Key::Down, Mods::default());
        assert_eq!(s.prepare.cursor, 1);
        s.key(Key::Enter, Mods::default());
        assert_eq!(songs(&s).len(), 3, "Enter adds the song under the keyboard");
    }

    #[test]
    fn a_set_travels_out_and_back_as_m3u8() {
        let (mut s, mut p) = state(12, 1920.0, 1080.0);
        let size = (1920.0, 1080.0);
        tap(&mut s, &mut p, Prep::Section(SETS), size);
        tap(&mut s, &mut p, Prep::NewSet, size);
        for _ in 0..3 {
            s.prepare_press(Prep::Gap(0));
            s.prepare_press(Prep::Offer(0));
        }
        frame(&mut s, &mut p, size.0, size.1);
        let dir = std::env::temp_dir().join(format!("prep-sets-{}", std::process::id()));
        let name = s.prepare.export_to(&dir).expect("written");
        let kept = songs(&s);
        s.prepare.sets.delete(0);
        assert_eq!(s.prepare.import_from(&dir), 1, "{name} comes back");
        frame(&mut s, &mut p, size.0, size.1);
        assert_eq!(songs(&s), kept);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn every_shape_draws_both_sections_with_a_sheet_and_asks_no_frames_at_rest() {
        for (w, h) in SHAPES {
            let (mut s, mut p) = state(40, w, h);
            let size = (w, h);
            let row = s.prepare.rows[2];
            s.prepare_press(Prep::Row(row));
            frame(&mut s, &mut p, w, h);
            assert!(s.hits.iter().any(|h| matches!(h.target, Target::Prepare(Prep::Part(_)))), "{w}x{h} map shown");
            s.prepare_press(Prep::Section(SETS));
            s.prepare_press(Prep::NewSet);
            for _ in 0..8 {
                s.prepare_press(Prep::Gap(0));
                s.prepare_press(Prep::Offer(0));
            }
            frame(&mut s, &mut p, w, h);
            tap(&mut s, &mut p, Prep::Gap(1), size);
            assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Offer(0))), "{w}x{h} offers shown");
            s.prepare.changed = None;
            s.view_at = None;
            frame(&mut s, &mut p, w, h);
            assert!(!s.prepare.moving(), "{w}x{h} at rest");
        }
    }

    #[test]
    #[ignore = "a measure: prints the time to fit 5000 mapped rows to a picked song"]
    fn fitting_the_rows_to_a_picked_song() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = state(5000, size.0, size.1);
        s.prepare_press(Prep::Row(0));
        frame(&mut s, &mut p, size.0, size.1);
        let mut best = f64::MAX;
        for _ in 0..5 {
            s.prepare.rev += 1;
            let t = std::time::Instant::now();
            frame(&mut s, &mut p, size.0, size.1);
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        assert!(s.prepare.fit.iter().filter(|f| f.is_some()).count() > 1000, "rows fitted");
        println!("MEASURE fitting 5000 rows to a picked song: {best:.2} ms");
    }

    #[test]
    fn a_frame_of_prepare_at_rest_costs_no_more_than_the_library_view() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = state(40, size.0, size.1);
        s.prepare_press(Prep::Section(SETS));
        s.prepare_press(Prep::NewSet);
        for _ in 0..8 {
            s.prepare_press(Prep::Gap(0));
            s.prepare_press(Prep::Offer(0));
        }
        frame(&mut s, &mut p, size.0, size.1);
        // The count of mapped songs is one for the whole process, and the tests beside this one map songs: a
        // frame is at rest only when that count stood still around it.
        let mut rested = false;
        for _ in 0..200 {
            let before = map::progress();
            frame(&mut s, &mut p, size.0, size.1);
            let rev = s.prepare.worked_rev;
            frame(&mut s, &mut p, size.0, size.1);
            if map::progress() == before && s.prepare.pool_tries == 0 {
                assert_eq!(s.prepare.worked_rev, rev, "nothing is worked out again for a frame at rest");
                rested = true;
                break;
            }
        }
        assert!(rested, "the count of mapped songs never stood still for two frames");
        let sets = (p.quads().len(), p.glyphs().len(), s.hits.len());
        s.prepare_press(Prep::Section(SONGS));
        frame(&mut s, &mut p, size.0, size.1);
        let songs = (p.quads().len(), p.glyphs().len(), s.hits.len());
        s.view = View::Ctl;
        frame(&mut s, &mut p, size.0, size.1);
        let lib = (p.quads().len(), p.glyphs().len(), s.hits.len());
        println!("quads, glyphs, hits: sets {sets:?}, songs {songs:?}, the controller view with its library {lib:?}");
        assert!(sets.0 <= lib.0 * 4 && songs.0 <= lib.0 * 2, "{sets:?} {songs:?} against {lib:?}");
    }
    /// The home at rest, on a drop and in a quiet bar, at the phone's size and a desktop's, written where
    /// PREPARE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn home_shots() {
        let Ok(dir) = std::env::var("PREPARE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let beat = 48_000.0 * 60.0 / 128.0;
        let moments = [("rest", None), ("drop", Some(([230, 150, 190], 33.0))), ("quiet", Some(([40, 26, 30], 40.5)))];
        for (tag, w, h, scale) in [("phone", 3088u32, 1440u32, 3.47f32), ("desktop", 1920, 1080, 1.0)] {
            let (lw, lh) = (w as f32 / scale, h as f32 / scale);
            for (name, playing) in moments {
                let (mut s, mut p) = state(12, lw, lh);
                s.prepare_press(Prep::Home);
                if let Some(([low, middle, top], at)) = playing {
                    let mut l = crate::state::Loaded::drawn(s.entries[0].clone(), 240, Default::default());
                    l.detail = vec![[0, low, middle, top]; 48_000 * 240 / 256].into();
                    l.grid = Some(sugar_analysis::Grid { bpm: 128.0, first_beat: 0.0 });
                    s.decks[0].loaded = Some(l);
                    (s.telemetry.decks[0].playing, s.telemetry.decks[0].position) = (true, beat * at);
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, lw, lh);
                let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
                gpu.render(&mut p, 0);
                gpu.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for c in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[c[2], c[1], c[0]]);
                        }
                    }
                    std::fs::write(format!("{dir}/{tag}-{name}.ppm"), out).unwrap();
                });
            }
        }
    }
}
