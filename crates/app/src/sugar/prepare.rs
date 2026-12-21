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
use crate::prepare::set::{self, Flag, Pick, Shape, Song, Totals};
use crate::prepare::{Chem, Join, Sets, Style as Way, Traits, chem, map};
use crate::state::{Key, Mods, State, Target, View};
use crate::theme;

const TEXT: u32 = theme::TEXT;
const DIM: u32 = theme::DIM;
const ACCENT: u32 = theme::ACCENT;
const AMBER: u32 = rgb(0xffd54f);
const HEAD: Style = Style::new(13.0, Weight::Semibold, TEXT);
const BODY: Style = Style::new(11.0, Weight::Regular, TEXT);
const SOFT: Style = Style::new(10.0, Weight::Regular, DIM);
const LABEL: Style = Style::new(9.0, Weight::Bold, DIM);
const BIG: Style = Style::new(18.0, Weight::Bold, TEXT);

/// The sections the control at the top switches between; another is added by adding its name here.
const SECTIONS: [&str; 3] = ["SONGS", "SETS", "MIXES"];
const SONGS: u8 = 0;
const SETS: u8 = 1;
/// Mashups and ready mixes: `mixes.rs`.
const MIX: u8 = 2;

mod mixes;
pub use mixes::Mx;
/// Wider than this, every pane has a column of its own.
const WIDE: f32 = 1100.0;
/// Narrower than this, one column with a sheet from the foot.
const NARROW: f32 = 700.0;
/// How long a song added, moved or a list of suggestions changed takes to settle in.
const SETTLE: Duration = Duration::from_millis(220);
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
    Shape(u8),
    /// The mix section's own.
    Mix(Mx),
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
    /// The library rows the search lets through.
    rows: Vec<usize>,
    rows_at: (String, usize),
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
    /// Where the open map's parts were drawn.
    parts: Vec<Rect>,
    pub(crate) mix: mixes::Mixer,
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
/// from the right, and upright one column with a sheet from the foot.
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
    } else if r.w >= NARROW {
        (split(if section == SONGS { 0.0 } else { (b.w * 0.24).clamp(170.0, 230.0) }, 0.0), true)
    } else {
        (split(0.0, 0.0), false)
    };
    let sheet = (sheet && r.w < WIDE).then(|| {
        if side {
            let w = (b.w * 0.56).min(520.0).round();
            Rect::new(b.x + b.w - w, b.y, w, b.h)
        } else {
            let h = (b.h * 0.64).round();
            Rect::new(b.x, b.y + b.h - h, b.w, h)
        }
    });
    Panes { head, cols, sheet }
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
            || self.mix.moving()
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
        if at != self.pool_at {
            self.pool = s
                .entries
                .iter()
                .filter_map(|e| {
                    let path = e.path()?;
                    let (traits, m) = crate::prepare::traits_of(path, &e.artist)?;
                    let song = Song::new(&path.to_string_lossy(), &e.artist, &e.title);
                    Some(Pick { song, traits, seconds: m.duration, map: Some(m) })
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
        if (s.query.as_str(), s.entries.len()) != (self.rows_at.0.as_str(), self.rows_at.1) {
            self.rows_at = (s.query.clone(), s.entries.len());
            let words: Vec<String> = fold(&s.query).split_whitespace().map(str::to_string).collect();
            self.rows = (0..s.entries.len())
                .filter(|&i| {
                    let e = &s.entries[i];
                    let all = fold(&format!("{} {}", e.title, e.artist));
                    e.path().is_some() && words.iter().all(|w| all.contains(w.as_str()))
                })
                .collect();
            // Every song listed here is one to map, an online song whose file came after the library's look too.
            map::also(self.rows.iter().filter_map(|&i| s.entries[i].path()));
            self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
            self.rev += 1;
        }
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
        if let Prep::Mix(m) = t {
            self.prepare.mix_hold(m, at);
        }
    }

    /// Two fingers on the mix timeline (their gap), or a trackpad's pinch (`by`): the timeline zooms.
    pub(crate) fn prepare_pinch(&mut self, x: f32, gap: Option<f32>, by: f32) -> bool {
        if self.view != View::Prepare || self.prepare.section != MIX {
            return false;
        }
        self.prepare.mix_pinch(x, gap, by);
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
    pub(crate) fn prepare_release(&mut self, t: Prep, at: (f32, f32)) -> bool {
        self.with_prepare(|pr, s| pr.release(s, t, at))
    }

    pub(crate) fn prepare_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        if self.view != View::Prepare {
            return false;
        }
        let ctrl = self.wheel_mods.ctrl;
        let pr = &mut self.prepare;
        if pr.section == MIX {
            return pr.mix_wheel(x, y, dy, ctrl);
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
        match t {
            Prep::Mix(m) => self.mix_press(s, m),
            Prep::Section(n) => {
                self.section = n;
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
                    map::first(std::path::Path::new(p));
                    s.toast = Some(("This song is mapped next".into(), crate::clock::now()));
                }
            }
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
                let (Some(p), Some(row)) = (self.picked.clone(), self.picked_entry(s)) else { return };
                let Some(m) = map::get(std::path::Path::new(&p)) else { return };
                let Some(sec) = m.sections.get(usize::from(n)) else { return };
                s.toast = Some((
                    format!(
                        "{} from {:.0} s: load the song on a free deck to hear it there",
                        sec.kind.name(),
                        sec.start
                    ),
                    crate::clock::now(),
                ));
                self.cursor = self.rows.iter().position(|&r| r == row).unwrap_or(self.cursor);
            }
            Prep::CloseSheet => {
                self.sheet = false;
                self.gap = None;
                self.join = None;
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
            Prep::Delete if self.set().is_some() => {
                self.sets.delete(self.open);
                self.open = self.open.saturating_sub(1);
                self.touched();
            }
            Prep::Export => {
                if let Some(dir) = folder()
                    && let Some(name) = self.export_to(&dir)
                {
                    s.toast = Some((format!("Saved {}", dir.join(name).display()), crate::clock::now()));
                }
            }
            Prep::Import => {
                let n = folder().map_or(0, |d| self.import_from(&d));
                s.toast = Some((format!("{n} sets brought in from the sets folder"), crate::clock::now()));
            }
            Prep::Item(i) => {
                self.item = Some(i);
                self.picked = self.set().and_then(|x| x.songs.get(i)).map(|x| x.path.clone());
                self.gap = None;
                self.join = None;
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
                self.gap = None;
                self.sheet = true;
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
            Prep::Order if self.set().is_some() => {
                self.sets.order(self.open, &self.pool);
                self.touched();
            }
            Prep::Fill if self.set().is_some() => {
                if self.set().is_some_and(|x| x.minutes == 0) {
                    let st = self.sets.sets[self.open].clone();
                    self.sets.edit(self.open, &st.notes, 60, st.shape);
                }
                self.sets.fill(self.open, &self.pool);
                self.touched();
            }
            Prep::Bridge => {
                let at = self.gap.or(self.item).unwrap_or(0).saturating_sub(usize::from(self.gap.is_some()));
                let n = self.sets.bridge(self.open, at, &self.pool);
                s.toast = Some((format!("{n} songs bridge the gap"), crate::clock::now()));
                self.touched();
            }
            Prep::Play => self.play(s),
            Prep::Way(n) => self.replan(|j| j.style = WAYS[usize::from(n) % WAYS.len()]),
            Prep::Bars(d) => self.replan(|j| {
                let steps = [2, 4, 8, 16, 32];
                let k = steps.iter().position(|&b| b >= j.bars).unwrap_or(2) as i32 + i32::from(d);
                j.bars = steps[k.clamp(0, 4) as usize];
            }),
            Prep::Exit(bar) => self.replan(|j| j.out_bar = u32::from(bar)),
            Prep::Entry(bar) => self.replan(|j| j.in_bar = u32::from(bar)),
            Prep::Shape(n) if self.set().is_some() => {
                let st = self.sets.sets[self.open].clone();
                let shape = [Shape::WarmUp, Shape::Peak, Shape::CoolDown, Shape::Journey][usize::from(n) % 4].clone();
                self.sets.edit(self.open, &st.notes, st.minutes, shape);
                self.touched();
            }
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

    /// Hands the open set to the decks: its songs go to the automix list in order, and the decks come up.
    fn play(&mut self, s: &mut State) {
        let Some(st) = self.set() else { return };
        let keys: Vec<String> = st
            .songs
            .iter()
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

    fn export_to(&self, dir: &std::path::Path) -> Option<String> {
        let st = self.set()?;
        std::fs::create_dir_all(dir).ok()?;
        let name = format!("{}.m3u8", st.name.replace(['/', '\\'], " "));
        let pool = &self.pool;
        let text = set::to_m3u8(st, |x| set::find(x, pool).map_or(0.0, |k| pool[k].seconds));
        std::fs::write(dir.join(&name), text).ok()?;
        Some(name)
    }

    /// Brings in each m3u8 of a folder whose set is not here yet; returns how many came in.
    fn import_from(&mut self, dir: &std::path::Path) -> usize {
        let Ok(files) = std::fs::read_dir(dir) else { return 0 };
        let mut n = 0;
        for f in files.flatten() {
            if f.path().extension().is_none_or(|e| e != "m3u8") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(f.path()) else { continue };
            let got = set::from_m3u8(&text);
            if got.songs.is_empty() || self.sets.sets.iter().any(|x| x.name == got.name) {
                continue;
            }
            let i = self.sets.new_set(&got.name);
            for song in got.songs {
                self.sets.add(i, song, None);
            }
            self.open = i;
            n += 1;
        }
        if n > 0 {
            self.touched();
        }
        n
    }

    fn drag(&mut self, t: Prep, x: f32, y: f32, delta: (f32, f32)) {
        match t {
            Prep::Mix(m) => self.mix_drag(m, x, y, delta),
            Prep::Row(i) if self.carry.is_some() || (delta.0.abs() > delta.1.abs() * 2.0 && delta.0.abs() > 2.0) => {
                self.carry = Some((i, (x, y)));
            }
            Prep::Row(_) | Prep::List => self.scroll[0] = (self.scroll[0] - delta.1).max(0.0),
            Prep::Item(i) if self.moving.is_some() || delta.1.abs() > 3.0 => self.moving = Some((i, y)),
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

    fn release(&mut self, s: &mut State, _t: Prep, at: (f32, f32)) -> bool {
        if self.mix_release() {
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
        if self.section == MIX {
            let open = self.mix.open.is_some();
            let m = match key {
                Key::Char('z') if m.ctrl && m.shift => Mx::Redo,
                Key::Char('z') if m.ctrl => Mx::Undo,
                Key::Char('y') if m.ctrl => Mx::Redo,
                Key::Char(' ') if open => Mx::Preview,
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
        let in_sets = self.section == SETS;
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
    s.prepare = pr;
}

fn chip(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, t: Prep) {
    let fill = if on {
        ACCENT
    } else if s.pressed(Target::Prepare(t)) {
        theme::PRESSED
    } else {
        theme::RAISED
    };
    p.rect(r.x, r.y, r.w, r.h, r.h.min(r.w) * 0.5, fill);
    let st = Style { colour: if on { rgb(0x151329) } else { TEXT }, ..LABEL };
    theme::centred(p, r, st, label);
    hit(s, r, Target::Prepare(t));
}

/// A row of chips from `x`, each as wide as its words; returns where the row ended.
fn chips(p: &mut Painter, s: &mut State, x: f32, y: f32, h: f32, items: &[(&str, bool, Prep)]) -> f32 {
    let mut x = x;
    for &(label, on, t) in items {
        let w = (p.text_width(LABEL, label) + 22.0).max(h);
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
        p.rect(r.x, r.y, r.w, r.h, 0.0, theme::BACKDROP);
        let sheet = self.sheet && (self.picked.is_some() || self.gap.is_some() || self.join.is_some());
        let panes = layout(r, self.section, sheet);
        self.head(p, s, panes.head);
        if self.section == MIX {
            let hh = panes.head.h;
            return self.mix_paint(p, s, Rect::new(r.x, r.y + hh, r.w, r.h - hh));
        }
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
            if a.w > 0.0 {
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
        if let Some((row, (x, y))) = self.carry
            && let Some(e) = s.entries.get(row)
        {
            let w = (p.text_width(BODY, &e.title) + 24.0).min(320.0);
            p.glass(x - w * 0.5, y - 18.0, w, 36.0, 18.0, fade(ACCENT, 0x60), 0, 1.0);
            p.text_in(x - w * 0.5 + 12.0, y + 4.0, w - 24.0, BODY, &e.title);
        }
    }

    fn head(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
        let tw = 96.0;
        let x = r.x + 12.0;
        let h = r.h - 12.0;
        p.outlined(x, r.y + 6.0, tw * SECTIONS.len() as f32, h, h * 0.5, theme::CONTROL, 1.0, theme::BORDER);
        for (n, name) in SECTIONS.iter().enumerate() {
            let b = Rect::new(x + n as f32 * tw, r.y + 6.0, tw, h);
            let on = usize::from(self.section) == n;
            if on {
                p.rect(b.x + 3.0, b.y + 3.0, b.w - 6.0, b.h - 6.0, (b.h - 6.0) * 0.5, ACCENT);
            }
            theme::centred(p, b, Style { colour: if on { rgb(0x151329) } else { DIM }, ..LABEL }, name);
            hit(s, b, Target::Prepare(Prep::Section(n as u8)));
        }
        // The same source as the rows listed and each row's "not mapped yet".
        let (done, wanted) = self.mapped;
        let words = if wanted == 0 { String::new() } else { format!("{done} of {wanted} songs mapped") };
        let wx = x + tw * SECTIONS.len() as f32 + 14.0;
        let room = r.x + r.w - wx - 12.0;
        if room > 120.0 && !words.is_empty() {
            p.text_in(wx, r.y + r.h * 0.5 + 2.0, room, SOFT, &words);
            if done < wanted {
                let lw = room.min(180.0);
                p.rect(wx, r.y + r.h * 0.5 + 8.0, lw, 2.0, 1.0, theme::RAISED);
                p.rect(wx, r.y + r.h * 0.5 + 8.0, lw * done as f32 / wanted as f32, 2.0, 1.0, ACCENT);
            }
        }
    }

    fn songs(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.areas[0] = r;
        hit(s, r, Target::Prepare(Prep::List));
        let rh = if r.w < WIDE { 56.0 } else { 46.0 };
        if self.rows.is_empty() {
            let say = if s.entries.is_empty() {
                "No songs in the library yet. Add a music folder in settings; each song is then mapped here."
            } else {
                "No song matches the search."
            };
            return empty(p, r, "Songs", say);
        }
        let most = (self.rows.len() as f32 * rh - r.h + 8.0).max(0.0);
        self.scroll[0] = self.scroll[0].min(most);
        let first = (self.scroll[0] / rh) as usize;
        let count = (r.h / rh) as usize + 2;
        let narrow = r.w < 560.0;
        for k in first..(first + count).min(self.rows.len()) {
            let row = self.rows[k];
            let y = r.y + k as f32 * rh - self.scroll[0];
            // Nothing clips, so a row that would hang past the foot waits until it fits.
            if y + rh > r.y + r.h + 0.5 {
                break;
            }
            let b = Rect::new(r.x + 8.0, y + 2.0, r.w - 16.0, rh - 4.0);
            let e = &s.entries[row];
            // Borrowed: a row on screen costs no copy of its path or names.
            let path = e.path().map(|x| x.to_string_lossy());
            let path: &str = path.as_deref().unwrap_or("");
            let on = self.picked.as_deref() == Some(path);
            let fill = if on {
                fade(ACCENT, 0x30)
            } else if k == self.cursor && self.section == SONGS {
                theme::PRESSED
            } else {
                theme::PANEL
            };
            p.rect(b.x, b.y, b.w, b.h, 8.0, fill);
            let (title, artist) = (&*e.title, &*e.artist);
            let fig = Rect::new(b.x + 8.0, b.y + (b.h - 22.0) * 0.5, 34.0, 22.0);
            figure(p, fig, self.fit.get(k).copied().flatten());
            let tx = fig.x + fig.w + 10.0;
            let facts_w = if narrow { 0.0 } else { 150.0 };
            let mini_w = (b.w * 0.3).clamp(70.0, 260.0);
            let text_w = b.w - (tx - b.x) - mini_w - facts_w - 20.0;
            p.text_in(tx, b.y + b.h * 0.5 - 2.0, text_w, BODY, title);
            p.text_in(tx, b.y + b.h * 0.5 + 12.0, text_w, SOFT, artist);
            let m = self.mini(path);
            let mr = Rect::new(b.x + b.w - mini_w - 8.0, b.y + 8.0, mini_w, b.h - 16.0);
            let full = self.pooled.get(path).and_then(|&k| self.pool[k].map.clone());
            match (&m, full) {
                (Some(mini), Some(full)) => {
                    miniature(p, mini, mr);
                    if facts_w > 0.0 {
                        let f = format!(
                            "{}  {:.0}  E{}",
                            full.key.map_or("-".into(), MusicKey::wheel),
                            full.bpm,
                            full.energy / 10
                        );
                        p.text_in(mr.x - facts_w, b.y + b.h * 0.5 + 4.0, facts_w - 8.0, SOFT, &f);
                    }
                }
                _ => theme::centred(p, mr, SOFT, "not mapped yet"),
            }
            hit(s, b, Target::Prepare(Prep::Row(row)));
        }
    }

    fn set_list(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.areas[0] = r;
        p.rect(r.x, r.y, r.w, r.h, 0.0, theme::PANEL);
        p.rect(r.x + r.w - 1.0, r.y, 1.0, r.h, 0.0, theme::SEPARATOR);
        hit(s, r, Target::Prepare(Prep::Sets));
        let bh = if r.w < WIDE { 44.0 } else { 34.0 };
        let mut y = r.y + 10.0;
        chip(p, s, Rect::new(r.x + 10.0, y, r.w - 20.0, bh), "NEW SET", false, Prep::NewSet);
        y += bh + 10.0;
        let rh = bh + 8.0;
        // Scrolled no further than the last set showing at the foot, above the buttons.
        let room = r.y + r.h - 2.0 * (bh + 8.0) - y;
        self.scroll[0] = self.scroll[0].min((self.sets.sets.len() as f32 * rh - room).max(0.0));
        for i in 0..self.sets.sets.len() {
            let yy = y + i as f32 * rh - self.scroll[0];
            if yy + rh < r.y || yy > r.y + r.h - 2.0 * (bh + 8.0) {
                continue;
            }
            let b = Rect::new(r.x + 8.0, yy, r.w - 16.0, rh - 4.0);
            let on = i == self.open;
            p.rect(b.x, b.y, b.w, b.h, 8.0, if on { fade(ACCENT, 0x30) } else { theme::RAISED });
            let st = &self.sets.sets[i];
            p.text_in(b.x + 10.0, b.y + b.h * 0.5 - 1.0, b.w - 20.0, BODY, &st.name);
            p.text_in(b.x + 10.0, b.y + b.h * 0.5 + 12.0, b.w - 20.0, SOFT, &format!("{} songs", st.songs.len()));
            hit(s, b, Target::Prepare(Prep::OpenSet(i)));
        }
        let fy = r.y + r.h - 2.0 * (bh + 8.0);
        p.rect(r.x, fy - 4.0, r.w, 1.0, 0.0, theme::SEPARATOR);
        let half = (r.w - 26.0) * 0.5;
        chip(p, s, Rect::new(r.x + 10.0, fy, half, bh), "COPY", false, Prep::Duplicate);
        chip(p, s, Rect::new(r.x + 16.0 + half, fy, half, bh), "DELETE", false, Prep::Delete);
        chip(p, s, Rect::new(r.x + 10.0, fy + bh + 6.0, half, bh), "IMPORT", false, Prep::Import);
        chip(p, s, Rect::new(r.x + 16.0 + half, fy + bh + 6.0, half, bh), "EXPORT", false, Prep::Export);
    }

    fn journey(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let narrow = r.w < NARROW;
        let bh = if r.w < WIDE || narrow { 44.0 } else { 32.0 };
        let mut y = r.y + 8.0;
        if narrow {
            let mut x = r.x + 8.0;
            for i in 0..self.sets.sets.len().min(3) {
                let name = self.sets.sets[i].name.clone();
                x = chips(p, s, x, y, bh, &[(&name, i == self.open, Prep::OpenSet(i))]);
            }
            chips(p, s, x, y, bh, &[("NEW", false, Prep::NewSet)]);
            y += bh + 8.0;
        }
        let Some(st) = self.set().cloned() else {
            return empty(
                p,
                Rect::new(r.x, y, r.w, r.h - (y - r.y)),
                "No sets yet",
                "Make one with NEW SET, then add songs from SONGS or with the + between songs.",
            );
        };
        let tools: [(&str, bool, Prep); 6] = [
            ("UNDO", false, Prep::Undo),
            ("REDO", false, Prep::Redo),
            ("ORDER", false, Prep::Order),
            ("FILL", false, Prep::Fill),
            ("BRIDGE", false, Prep::Bridge),
            ("PLAY SET", false, Prep::Play),
        ];
        let mut x = r.x + 10.0;
        let mut tx = r.x + 10.0;
        for t in tools {
            let w = (p.text_width(LABEL, t.0) + 22.0).max(bh);
            if tx + w > r.x + r.w - 8.0 {
                tx = r.x + 10.0;
                y += bh + 6.0;
            }
            x = chips(p, s, tx, y, bh, &[t]);
            tx = x;
        }
        let _ = x;
        y += bh + 8.0;
        let shape_h = if narrow { 104.0 } else { 120.0 };
        self.shape(p, s, &st, Rect::new(r.x + 8.0, y, r.w - 16.0, shape_h));
        y += shape_h + 8.0;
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
        theme::centred(p, Rect::new(c.x, c.y, 28.0, c.h), LABEL, &format!("{}", i + 1));
        let mini_w = (c.w * 0.26).clamp(60.0, 240.0);
        let tw = pin.x - c.x - 40.0 - mini_w - 12.0;
        p.text_in(c.x + 30.0, c.y + c.h * 0.5 - 3.0, tw, BODY, &song.title);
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
        p.text_in(c.x + 30.0, c.y + c.h * 0.5 + 12.0, tw, SOFT, &facts);
        if let Some(m) = self.mini(&song.path) {
            miniature(p, &m, Rect::new(pin.x - mini_w - 12.0, c.y + 12.0, mini_w, c.h - 24.0));
        }
        chip(p, s, pin, if song.pinned { "PINNED" } else { "PIN" }, song.pinned, Prep::Pin(i));
        chip(p, s, out, "X", false, Prep::Remove(i));
        hit(s, Rect::new(c.x, c.y, pin.x - c.x - 4.0, c.h), Target::Prepare(Prep::Item(i)));
    }

    fn join_row(&mut self, p: &mut Painter, s: &mut State, i: usize, r: Rect) {
        let flag = self.worked.flags.iter().find(|f| f.at == i).cloned();
        let c = self.worked.joins.get(i).cloned().flatten();
        let mid = r.y + r.h * 0.5;
        p.rect(r.x + 40.0, r.y, 2.0, r.h, 1.0, c.as_ref().map_or(theme::BORDER, |c| fade(chem::colour(c.score), 0x90)));
        let plus = Rect::new(r.x + 4.0, mid - 16.0, 32.0, 32.0);
        chip(p, s, plus, "+", self.gap == Some(i + 1), Prep::Gap(i + 1));
        let fig = Rect::new(r.x + 52.0, mid - 11.0, 36.0, 22.0);
        figure(p, fig, c.as_ref().map(|c| c.score));
        let room = r.w - 100.0 - if flag.is_some() { 70.0 } else { 0.0 };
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
        p.text_in(fig.x + fig.w + 10.0, mid - 2.0, room, SOFT, &line);
        p.text_in(fig.x + fig.w + 10.0, mid + 12.0, room, Style { colour: TEXT, ..SOFT }, &plan);
        if let Some(f) = flag {
            p.rect(r.x + 40.0, r.y + 4.0, 2.0, r.h - 8.0, 1.0, AMBER);
            let b = Rect::new(r.x + r.w - 64.0, mid - 15.0, 60.0, 30.0);
            p.outlined(b.x, b.y, b.w, b.h, 15.0, fade(AMBER, 0x30), 1.0, AMBER);
            theme::centred(p, b, Style { colour: AMBER, ..LABEL }, "FIX");
            hit(s, b, Target::Prepare(Prep::Gap(i + 1)));
            let _ = f.fix;
        }
        hit(s, Rect::new(fig.x, r.y, r.w - (fig.x - r.x) - 70.0, r.h), Target::Prepare(Prep::Join(i)));
    }

    /// The set's shape: the energy of its songs over the wished curve, the singing under it, the length and the
    /// key path in words, and the curve's choices.
    fn shape(&mut self, p: &mut Painter, s: &mut State, st: &set::Set, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 10.0, theme::PANEL);
        let t = &self.worked.totals;
        let mins = t.seconds / 60.0;
        let wished = if st.minutes > 0 { format!(" of {} min wished", st.minutes) } else { String::new() };
        p.text_in(r.x + 12.0, r.y + 18.0, r.w * 0.5, HEAD, &st.name);
        let len = format!("{} songs, {:.0} min{wished}", st.songs.len(), mins);
        let lw = p.text_width(SOFT, &len);
        p.text(r.x + r.w - lw - 12.0, r.y + 18.0, SOFT, &len);
        let g = Rect::new(r.x + 12.0, r.y + 28.0, r.w - 24.0, r.h - 64.0);
        p.rect(g.x, g.y, g.w, g.h, 4.0, theme::WELL);
        let n = st.songs.len().max(2) as f32 - 1.0;
        let wished_at = |x: f32| g.y + g.h * (1.0 - st.shape.at(x));
        let steps = 24;
        for k in 0..steps {
            let (a, b) = (k as f32 / steps as f32, (k + 1) as f32 / steps as f32);
            p.line((g.x + a * g.w, wished_at(a)), (g.x + b * g.w, wished_at(b)), 2.0, fade(DIM, 0x80));
        }
        let pts: Vec<(f32, f32)> =
            t.energy.iter().enumerate().map(|(i, e)| (g.x + i as f32 / n * g.w, g.y + g.h * (1.0 - e))).collect();
        for w in pts.windows(2) {
            p.line(w[0], w[1], 2.5, ACCENT);
        }
        for (i, &(x, y)) in pts.iter().enumerate() {
            p.rect(x - 3.0, y - 3.0, 6.0, 6.0, 3.0, ACCENT);
            let v = f32::from(self.worked.sung.get(i).copied().unwrap_or(0)) / 100.0;
            p.rect(x - 2.0, g.y + g.h - v * g.h * 0.35, 4.0, v * g.h * 0.35, 1.0, fade(rgb(0xffffff), 0x70));
        }
        let names = ["WARM UP", "PEAK", "COOL DOWN", "JOURNEY"];
        let on = |n: usize| match st.shape {
            Shape::WarmUp => n == 0,
            Shape::Peak => n == 1,
            Shape::CoolDown => n == 2,
            Shape::Journey => n == 3,
            Shape::Drawn(_) => false,
        };
        let y = r.y + r.h - 30.0;
        let items: Vec<(&str, bool, Prep)> =
            names.iter().enumerate().map(|(n, l)| (*l, on(n), Prep::Shape(n as u8))).collect();
        let end = chips(p, s, r.x + 12.0, y, 24.0, &items);
        p.text_in(end + 6.0, y + 16.0, r.x + r.w - end - 18.0, SOFT, &fitted_keys(p, &t.keys, r.x + r.w - end - 18.0));
    }

    fn inspector(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 0.0, theme::PANEL);
        p.rect(r.x, r.y, 1.0, r.h, 0.0, theme::SEPARATOR);
        self.areas[2] = r;
        hit(s, r, Target::Prepare(Prep::Sheet));
        let inner = Rect::new(r.x + 14.0, r.y + 12.0, r.w - 28.0, r.h - 24.0);
        if self.gap.is_some() {
            self.suggestions(p, s, inner);
        } else if self.join.is_some() {
            self.join_editor(p, s, inner);
        } else if self.picked.is_some() {
            self.song_map(p, s, inner);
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
        if self.gap.is_some() {
            self.suggestions(p, s, inner);
        } else if self.join.is_some() {
            self.join_editor(p, s, inner);
        } else {
            self.song_map(p, s, inner);
        }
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
                &[("MAP THIS SONG NOW", false, Prep::MapNow), ("ADD TO SET", false, Prep::AddPicked)],
            );
            return;
        };
        let strip_h = (r.h * 0.34).clamp(110.0, 220.0);
        let g = Rect::new(r.x, r.y + 50.0, r.w, strip_h);
        self.strip(p, s, &m, g);
        let mut y = g.y + g.h + 30.0;
        chips(p, s, r.x, y - 4.0, bh, &[("ADD TO SET", false, Prep::AddPicked), ("MAP AGAIN", false, Prep::MapNow)]);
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
            (
                "VOICE",
                format!("{} register, {} tone, {delivery}, sung in {}% of the song", v.register(), v.tone(), v.share),
            ),
            (
                "MEASURED",
                if measured {
                    "by the vocal network".into()
                } else {
                    "guessed from the mix, not by the vocal network".into()
                },
            ),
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

    const SHAPES: [(f32, f32); 7] = [
        (1920.0, 1080.0),
        (2560.0, 1440.0),
        (3440.0, 1440.0),
        (1366.0, 768.0),
        (2316.0 / 2.6, 1080.0 / 2.6),
        (1080.0 / 2.6, 2316.0 / 2.6),
        (800.0, 600.0),
    ];

    fn state(n: usize, w: f32, h: f32) -> (State, Painter) {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.entries.clear();
        for i in 0..n {
            let path = std::path::PathBuf::from(format!("/nowhere/prep{i}.mp3"));
            map::put(&path, made_map(i));
            s.entries.push(library::file(path, &format!("Song {i}"), &format!("Artist {}", i % 9), "Music"));
        }
        s.view = View::Prepare;
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        frame(&mut s, &mut p, w, h);
        (s, p)
    }

    fn frame(s: &mut State, p: &mut Painter, w: f32, h: f32) {
        p.begin(1.0);
        crate::sugar::paint(p, s, w, h);
    }

    fn spot(s: &State, t: Prep) -> (f32, f32) {
        let r = s
            .hits
            .iter()
            .rev()
            .find(|h| h.target == Target::Prepare(t))
            .unwrap_or_else(|| panic!("{t:?} laid out"))
            .rect;
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    fn tap(s: &mut State, p: &mut Painter, t: Prep, (w, h): (f32, f32)) {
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

    /// Pictures of both sections with a set of five at the owner's shapes, for eyes; written to /tmp/prep/.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures_of_prepare() {
        let shapes = [("desk", 1920.0, 1080.0, 1.0), ("laptop", 1366.0, 768.0, 1.0)];
        let phones = [("side", 2316.0, 1080.0, 2.6), ("upright", 1080.0, 2316.0, 2.6), ("small", 800.0, 600.0, 1.0)];
        std::fs::create_dir_all("/tmp/prep").unwrap();
        // PREP_SHAPE=<name> draws only that shape.
        let only = std::env::var("PREP_SHAPE").ok();
        for (name, w, h, scale) in shapes.into_iter().chain(phones) {
            if only.as_deref().is_some_and(|o| o != name) {
                continue;
            }
            let size = (w / scale, h / scale);
            let (mut s, mut p) = state(40, size.0, size.1);
            let row = s.prepare.rows[2];
            tap(&mut s, &mut p, Prep::Row(row), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-songs"));
            shut(&mut s, &mut p, size);
            tap(&mut s, &mut p, Prep::Section(SETS), size);
            tap(&mut s, &mut p, Prep::NewSet, size);
            for n in 0..5 {
                shut(&mut s, &mut p, size);
                // The journey's foot, as a finger would scroll to it on a short screen.
                s.prepare.scroll[1] = f32::MAX;
                frame(&mut s, &mut p, size.0, size.1);
                tap(&mut s, &mut p, Prep::Gap(n), size);
                tap(&mut s, &mut p, Prep::Offer(0), size);
            }
            shoot(&mut s, &mut p, (w, h, scale), &format!("{name}-sets"));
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
        let phones = [("side", 2316.0, 1080.0, 2.6), ("upright", 1080.0, 2316.0, 2.6), ("small", 800.0, 600.0, 1.0)];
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

    /// On the upright phone the clip being edited is never under the clip panel.
    #[test]
    fn the_chosen_clip_stays_in_sight_above_the_panel_on_the_upright_phone() {
        let size = (1080.0 / 2.6, 2316.0 / 2.6);
        let (mut s, mut p) = mixing(size.0, size.1);
        tap(&mut s, &mut p, Prep::Mix(Mx::Open(0)), size);
        tap(&mut s, &mut p, Prep::Mix(Mx::Clip(0, 0)), size);
        let fx = u16::try_from(s.prepare.mix.mixes.mixes[0].lanes.len() - 1).unwrap();
        let sheet_top = |s: &State| {
            s.hits
                .iter()
                .filter(|h| h.target == Target::Prepare(Prep::Mix(Mx::Sheet)))
                .map(|h| h.rect.y)
                .fold(f32::MAX, f32::min)
        };
        let clear = |s: &State, t: Prep| {
            s.hits.iter().any(|h| h.target == Target::Prepare(t) && h.rect.y + h.rect.h <= sheet_top(s) + 0.5)
        };
        assert!(size.1 - sheet_top(&s) <= size.1 * 0.5 + 1.0, "the panel takes at most half the screen");
        if !clear(&s, Prep::Mix(Mx::Clip(fx, 0))) {
            // The lane's head, where a drag moves the lanes and not a clip.
            let head = s.hits.iter().find(|h| h.target == Target::Prepare(Prep::Mix(Mx::Lane(0)))).unwrap().rect;
            let (x, y) = (head.x + head.w * 0.5, head.y + 12.0);
            s.pointer_down(3, x, y);
            for k in 1..=8 {
                s.pointer_move(3, x, y - 160.0 * k as f32 / 8.0);
            }
            s.pointer_up(3, y - 160.0);
            frame(&mut s, &mut p, size.0, size.1);
        }
        assert!(clear(&s, Prep::Mix(Mx::Clip(fx, 0))), "the effect clip can be reached above the panel");
        tap(&mut s, &mut p, Prep::Mix(Mx::Clip(fx, 0)), size);
        assert_eq!(s.prepare.mix_chosen().map(|a| a.lane), Some(usize::from(fx)), "the effect clip is chosen");
        assert!(clear(&s, Prep::Mix(Mx::Clip(fx, 0))), "the chosen clip is in sight while it is edited");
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

    fn wait(s: &mut State, p: &mut Painter, size: (f32, f32), until: impl Fn(&State) -> bool) {
        let t0 = std::time::Instant::now();
        while !until(s) {
            assert!(t0.elapsed().as_secs() < 60, "waited a minute");
            std::thread::sleep(std::time::Duration::from_millis(20));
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

    fn shoot(s: &mut State, p: &mut Painter, (w, h, scale): (f32, f32, f32), name: &str) {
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
        tap(&mut s, &mut p, Prep::Row(row), size);
        assert_eq!(s.prepare.picked.as_deref(), Some("/nowhere/prep3.mp3"));
        let parts = s.hits.iter().filter(|h| matches!(h.target, Target::Prepare(Prep::Part(_)))).count();
        assert_eq!(parts, 8, "each section of the map can be touched");
        tap(&mut s, &mut p, Prep::Part(3), size);
        assert!(s.toast.as_ref().is_some_and(|t| t.0.starts_with("Chorus")));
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
        tap(&mut s, &mut p, Prep::Item(0), size);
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
        let (x, y) = spot(&s, Prep::Item(0));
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
        // From the songs list on the left, dragged sideways onto the journey.
        tap(&mut s, &mut p, Prep::Section(SONGS), size);
        tap(&mut s, &mut p, Prep::Section(SETS), size);
        s.prepare.section = SONGS;
        frame(&mut s, &mut p, size.0, size.1);
        let row = s.prepare.rows[7];
        let (x, y) = spot(&s, Prep::Row(row));
        s.prepare.section = SETS;
        frame(&mut s, &mut p, size.0, size.1);
        s.prepare.areas[1] = Rect::new(0.0, 0.0, size.0, size.1);
        s.prepare.drag(Prep::Row(row), x + 30.0, y, (30.0, 0.0));
        assert!(s.prepare.carry.is_some() && s.prepare.moving());
        assert!(s.prepare_release(Prep::Row(row), (x + 300.0, 1000.0)));
        assert_eq!(songs(&s).last().map(String::as_str), Some(&*s.entries[row].title));
        s.prepare.section = SONGS;
        s.prepare.cursor = 0;
        s.key(Key::Down, Mods::default());
        assert_eq!(s.prepare.cursor, 1);
        s.key(Key::Enter, Mods::default());
        assert_eq!(songs(&s).len(), 4, "Enter adds the song under the keyboard");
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
}
