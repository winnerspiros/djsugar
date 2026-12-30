//! Prepare's songs: its own search box, filter chips and sorts, swipes (right holds a song on the shortlist,
//! left tags it), a finger held to choose many with actions for them all, smart lists saved from a search,
//! one sheet that edits every chosen song, and the shortlist tray.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use djsugar_engine::key::Key as MusicKey;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{ACCENT, AMBER, DIM, Prep, Prepare, SONGS, TEXT, WIDE, empty, figure, fold, look, miniature};
use crate::prepare::map;
use crate::prepare::marks::{Across, Edit, Marks, tag_word};
use crate::prepare::query::{Expr, Facts, Key as WheelKey, Status, Views};
use crate::state::{Key, Mods, State, Target};
use crate::sugar::{fade, hit};
use crate::theme;

use super::look::{FINGER as TOUCH, GAP};
const LABEL: Style = Style::new(13.0, Weight::Semibold, TEXT);
const TITLE: Style = Style::new(15.0, Weight::Semibold, TEXT);
const LINE: Style = Style::new(13.0, Weight::Regular, DIM);
const GREEN: u32 = rgb(0x30c158);
const BLUE: u32 = rgb(0x4a9eff);
/// How far a row slides before letting go acts on it.
const SWIPE: f32 = 88.0;
/// How long the line saying what a change did, with its undo, stays.
const SAID: Duration = Duration::from_secs(6);
/// The shortlist tray's height when folded.
pub(super) const TRAY: f32 = 64.0;

/// The filter chips, each opening its choices under the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    Sort,
    Bpm,
    Key,
    Energy,
    Rating,
    Tag,
    Status,
    Source,
}

const CHIPS: [(Chip, &str); 8] = [
    (Chip::Sort, "SORT"),
    (Chip::Bpm, "BPM"),
    (Chip::Key, "KEY"),
    (Chip::Energy, "ENERGY"),
    (Chip::Rating, "STARS"),
    (Chip::Tag, "TAG"),
    (Chip::Status, "STATUS"),
    (Chip::Source, "SOURCE"),
];
const SORTS: [&str; 9] = ["FIT", "TITLE", "ARTIST", "BPM", "KEY", "ENERGY", "STARS", "PLAYS", "TIME"];
const RATINGS: [(&str, &str); 5] =
    [("ANY", ""), ("NONE YET", "rating<1"), ("3 UP", "rating>=3"), ("4 UP", "rating>=4"), ("5", "rating:5")];
const BPMS: [(&str, &str); 8] = [
    ("ANY", ""),
    ("UNDER 100", "bpm<100"),
    ("100-115", "bpm:100-115"),
    ("115-122", "bpm:115-122"),
    ("122-128", "bpm:122-128"),
    ("128-135", "bpm:128-135"),
    ("135-150", "bpm:135-150"),
    ("150 UP", "bpm>=150"),
];
const ENERGIES: [(&str, &str); 5] = [
    ("ANY", ""),
    ("LOW 1-3", "energy:1-3"),
    ("MID 4-6", "energy:4-6"),
    ("HIGH 7-8", "energy:7-8"),
    ("PEAK 9-10", "energy:9-10"),
];
const STATUSES: [&str; 4] = ["ANY", "UNMAPPED", "MAPPED", "READY"];
/// Choices of the key chip before the 24 keys: any, and those that mix with the song picked.
const KEY_FIRST: u16 = 2;

/// What a press on the browser touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bx {
    Field,
    Wipe,
    Chip(Chip),
    Choice(Chip, u16),
    Clear,
    /// A song of the list, by its place in the library.
    Row(usize),
    /// A column's head: sorts by it, and a second press turns the order round.
    Sort(u8),
    /// On a phone, the filter chips shown or folded away behind one pill.
    Filters,
    /// A row's play button: its loudest part heard, or the preview stopped.
    Hear(usize),
    /// A row's stars, by its place in the library and the star pressed.
    Star(usize, u8),
    All,
    Shortlist,
    Edit,
    Done,
    Undo,
    Redo,
    /// The sheet's energy: 0 keeps each song's, 11 gives back the measured one, else that energy.
    Energy(u8),
    /// The sheet's ready: 0 keeps, 1 ready, 2 not.
    Ready(u8),
    /// The sheet's stars: 0 keeps, 6 takes them off, else that many.
    Rating(u8),
    Tag(u16),
    TagField,
    AddTag,
    Apply,
    Cancel,
    Sheet,
    /// A song on the tray, by its place on the shortlist.
    Tray(usize),
    TrayOpen,
    TraySet,
    TrayChoose,
    TrayClear,
    TrayDrop(usize),
    /// A smart list, by its place: its search put in the box.
    View(u8),
    /// The search and the filters kept as a smart list, or the one shown forgotten.
    SaveView,
    /// The chosen songs: none of them, added to the open set, mapped, or made ready (unready when all are).
    Nothing,
    AddChosen,
    MapChosen,
    ReadyChosen,
}

/// The play button's size in a row.
const HEAR: f32 = 34.0;
const TAG: Style = Style::new(9.0, Weight::Bold, TEXT);
/// A column's head that sorts nothing: the song's shape.
const NO_SORT: u8 = u8::MAX;

/// A column of the list right of the titles: its head, the sort it stands for and its width.
struct Col {
    head: &'static str,
    sort: u8,
    w: f32,
}

/// The columns that fit beside titles given at least 220 points, the most wanted first, in reading order.
fn columns(room: f32) -> Vec<Col> {
    let all = [
        ("KEY", 4, 64.0),
        ("BPM", 3, 56.0),
        ("ENERGY", 5, 88.0),
        ("STARS", 6, 92.0),
        ("PLAYS", 7, 60.0),
        ("TIME", 8, 60.0),
    ];
    let want = [0, 1, 2, 3, 6, 5, 4];
    let mut keep = [false; 7];
    let mut used = 0.0;
    let shape = (room * 0.18).clamp(120.0, 200.0);
    for k in want {
        let w = if k == 6 { shape } else { all[k].2 };
        if room - used - w < 220.0 {
            break;
        }
        keep[k] = true;
        used += w;
    }
    let mut v: Vec<Col> =
        (0..6).filter(|&k| keep[k]).map(|k| Col { head: all[k].0, sort: all[k].1, w: all[k].2 }).collect();
    if keep[6] {
        v.push(Col { head: "SHAPE", sort: NO_SORT, w: shape });
    }
    v
}

/// A round play button, lit with a pause sign while its song is heard; a finger gets a 48 point square.
fn hear_button(p: &mut Painter, s: &mut State, r: Rect, playing: bool, t: Bx) {
    let target = Target::Prepare(Prep::Find(t));
    let (cx, cy, rad) = (r.x + r.w * 0.5, r.y + r.h * 0.5, r.w * 0.5);
    let fill = if playing {
        ACCENT
    } else if s.pressed(target) {
        theme::PRESSED
    } else {
        theme::RAISED
    };
    p.outlined(r.x, r.y, r.w, r.h, rad, fill, 1.0, if playing { ACCENT } else { theme::BORDER });
    if playing {
        let ink = rgb(0x151329);
        p.rect(cx - 5.0, cy - 6.0, 3.5, 12.0, 1.0, ink);
        p.rect(cx + 1.5, cy - 6.0, 3.5, 12.0, 1.0, ink);
    } else {
        p.tri([(cx - 4.0, cy - 7.0), (cx - 4.0, cy + 7.0), (cx + 7.0, cy)], 1.0, TEXT);
    }
    let pad = ((TOUCH - r.w) * 0.5).max(0.0);
    hit(s, Rect::new(r.x - pad, r.y - pad, r.w + pad * 2.0, r.h + pad * 2.0), target);
}

/// Pills to lay out: each one's words, whether it is on, and what it does.
type Pills = Vec<(String, bool, Bx)>;

/// Which of the browser's fields is typed into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typing {
    Search,
    Tag,
    /// The words of a set or playlist to make.
    Ask,
}

/// A finger on a row or a tray song: how far it went and which way it was read.
#[derive(Clone, Copy, Debug)]
struct Touch {
    on: Bx,
    went: (f32, f32),
    /// Decided once it moved: sideways (true) or along the list.
    sideways: Option<bool>,
    held: bool,
    /// The library song under it, carried to a set when a tray song is dragged.
    entry: Option<usize>,
}

/// The edit sheet: the songs it edits and the change made so far.
#[derive(Clone, Debug)]
struct Sheet {
    paths: Vec<String>,
    edit: Edit,
    /// Opened by a swipe on one song, for its tags first.
    quick: bool,
    scroll: f32,
}

/// The browser's own state, one field of `Prepare`.
#[derive(Debug, Default)]
pub struct Finder {
    pub marks: Marks,
    words: String,
    tag_words: String,
    pub(super) ask_words: String,
    pub(crate) typing: Option<Typing>,
    sort: u8,
    /// The sort turned round: the most first for a word or a number sort.
    desc: bool,
    rating: u8,
    /// The cursor was moved by a key: the list scrolls to show it.
    pub(super) follow: bool,
    /// How many rows the list shows, for a page key.
    page: usize,
    /// The filter chips shown on a phone.
    filters: bool,
    bpm: u8,
    key: u16,
    energy: u8,
    status: u8,
    tag: Option<Box<str>>,
    source: Option<Box<str>>,
    open: Option<Chip>,
    selecting: bool,
    chosen: HashSet<String>,
    touch: Option<Touch>,
    sheet: Option<Sheet>,
    said: Option<(String, Instant)>,
    pub(super) tray_open: bool,
    rev: u64,
    at: (u64, u64, u64, usize, usize, Option<String>),
    /// Why the words typed do not read as a query; then they are matched as plain words.
    error: Option<String>,
    /// The smart lists, read from the disk at first sight.
    views: Option<Views>,
}

impl Finder {
    /// The words of the field typed into, for the text input.
    pub(crate) fn text(&self) -> &String {
        match self.typing {
            Some(Typing::Tag) => &self.tag_words,
            Some(Typing::Ask) => &self.ask_words,
            _ => &self.words,
        }
    }

    pub(crate) fn text_mut(&mut self) -> &mut String {
        match self.typing {
            Some(Typing::Tag) => &mut self.tag_words,
            Some(Typing::Ask) => &mut self.ask_words,
            _ => &mut self.words,
        }
    }

    /// The words typed changed.
    pub(crate) fn typed(&mut self) {
        if self.typing == Some(Typing::Search) || self.typing.is_none() {
            self.rev += 1;
        }
    }

    /// A press anywhere: the field touched is typed into, any other touch ends the typing.
    pub(crate) fn focus(&mut self, t: Option<Target>) {
        self.typing = match t {
            Some(Target::Prepare(Prep::Find(Bx::Field | Bx::Wipe))) => Some(Typing::Search),
            Some(Target::Prepare(Prep::Find(Bx::TagField | Bx::AddTag))) => Some(Typing::Tag),
            Some(Target::Prepare(Prep::Make(super::Mk::Field))) => Some(Typing::Ask),
            _ => None,
        };
    }

    /// Whether something here still moves, so frames are wanted.
    pub(super) fn busy(&self) -> bool {
        self.touch.is_some_and(|t| t.sideways == Some(true))
            || self.said.as_ref().is_some_and(|(_, at)| crate::clock::elapsed(*at) < SAID)
    }

    fn say(&mut self, words: String) {
        self.said = Some((words, crate::clock::now()));
    }

    /// The query the chips stand for; the key chip's fitting keys need the picked song's key.
    fn terms(&self, picked: Option<MusicKey>) -> String {
        let mut t: Vec<String> = Vec::new();
        t.push(BPMS[usize::from(self.bpm)].1.into());
        t.push(ENERGIES[usize::from(self.energy)].1.into());
        t.push(RATINGS[usize::from(self.rating)].1.into());
        match self.key {
            0 => {}
            1 => t.extend(picked.map(|k| format!("key:{}~", k.camelot()))),
            n => t.push(format!("key:{}", wheel_name(n - KEY_FIRST))),
        }
        if let Some(g) = &self.tag {
            t.push(format!("tag:{g}"));
        }
        if self.status > 0 {
            t.push(format!("status:{}", Status::ALL[usize::from(self.status) - 1].word()));
        }
        t.retain(|x| !x.is_empty());
        t.join(" ")
    }

    /// The search typed and the chips' terms as one query, as a smart list keeps it.
    fn query(&self, picked: Option<MusicKey>) -> String {
        let chips = self.terms(picked);
        let typed = self.words.trim();
        match (typed.is_empty(), chips.is_empty()) {
            (true, _) => chips,
            (false, true) => typed.to_string(),
            (false, false) => format!("{typed} {chips}"),
        }
    }

    fn views(&mut self) -> &mut Views {
        self.views.get_or_insert_with(Views::load)
    }

    fn filtered(&self) -> bool {
        self.bpm + self.energy + self.status + self.rating > 0
            || self.key > 0
            || self.tag.is_some()
            || self.source.is_some()
    }

    /// What a chip says: its name, and its choice when one is made.
    fn chip_words(&self, c: Chip, name: &str) -> (String, bool) {
        let chosen = match c {
            Chip::Sort => Some(SORTS[usize::from(self.sort)].to_string()),
            Chip::Bpm => (self.bpm > 0).then(|| BPMS[usize::from(self.bpm)].0.to_string()),
            Chip::Energy => (self.energy > 0).then(|| ENERGIES[usize::from(self.energy)].0.to_string()),
            Chip::Rating => (self.rating > 0).then(|| RATINGS[usize::from(self.rating)].0.to_string()),
            Chip::Key => match self.key {
                0 => None,
                1 => Some("FITS".into()),
                n => Some(wheel_name(n - KEY_FIRST)),
            },
            Chip::Tag => self.tag.as_deref().map(str::to_string),
            Chip::Status => (self.status > 0).then(|| STATUSES[usize::from(self.status)].to_string()),
            Chip::Source => self.source.as_deref().map(str::to_string),
        };
        let on = c != Chip::Sort && chosen.is_some();
        (chosen.map_or_else(|| name.to_string(), |w| format!("{name} {w}")), on)
    }

    /// The choices a chip offers, and which is chosen.
    fn choices(&self, c: Chip, folders: &[&str]) -> (Vec<String>, u16) {
        let words = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        match c {
            Chip::Sort => (words(&SORTS), u16::from(self.sort)),
            Chip::Bpm => (BPMS.iter().map(|x| x.0.to_string()).collect(), u16::from(self.bpm)),
            Chip::Energy => (ENERGIES.iter().map(|x| x.0.to_string()).collect(), u16::from(self.energy)),
            Chip::Rating => (RATINGS.iter().map(|x| x.0.to_string()).collect(), u16::from(self.rating)),
            Chip::Status => (words(&STATUSES), u16::from(self.status)),
            Chip::Key => {
                let mut v = words(&["ANY", "FITS PICKED"]);
                v.extend((0..24).map(wheel_name));
                (v, self.key)
            }
            Chip::Tag => {
                let tags = self.marks.tags();
                let at = self.tag.as_ref().and_then(|t| tags.iter().position(|x| x == t)).map_or(0, |k| k + 1);
                let mut v = words(&["ANY"]);
                v.extend(tags.iter().map(|t| t.to_string()));
                (v, at as u16)
            }
            Chip::Source => {
                let at =
                    self.source.as_ref().and_then(|t| folders.iter().position(|x| **x == **t)).map_or(0, |k| k + 1);
                let mut v = words(&["ANY"]);
                v.extend(words(folders));
                (v, at as u16)
            }
        }
    }

    fn choose(&mut self, c: Chip, n: u16, folders: &[&str]) {
        match c {
            Chip::Sort => (self.sort, self.desc) = ((n as usize).min(SORTS.len() - 1) as u8, false),
            Chip::Rating => self.rating = (n as usize).min(RATINGS.len() - 1) as u8,
            Chip::Bpm => self.bpm = (n as usize).min(BPMS.len() - 1) as u8,
            Chip::Energy => self.energy = (n as usize).min(ENERGIES.len() - 1) as u8,
            Chip::Status => self.status = (n as usize).min(STATUSES.len() - 1) as u8,
            Chip::Key => self.key = n.min(KEY_FIRST + 23),
            Chip::Tag => self.tag = n.checked_sub(1).and_then(|k| self.marks.tags().get(usize::from(k)).cloned()),
            Chip::Source => {
                self.source = n.checked_sub(1).and_then(|k| folders.get(usize::from(k)).map(|f| (*f).into()))
            }
        }
        self.open = None;
        self.rev += 1;
    }
}

/// Every folder the library's songs come from, in order.
fn folders(s: &State) -> Vec<&str> {
    let mut v: Vec<&str> = s.entries.iter().map(|e| &*e.folder).filter(|f| !f.is_empty()).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The 24 keys in wheel order: 1A to 12A, then 1B to 12B.
fn wheel_name(n: u16) -> String {
    format!("{}{}", n % 12 + 1, if n < 12 { 'A' } else { 'B' })
}

fn pill(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, t: Bx) {
    let target = Target::Prepare(Prep::Find(t));
    let fill = if s.pressed(target) {
        theme::PRESSED
    } else if on {
        fade(ACCENT, 0x30)
    } else {
        theme::RAISED
    };
    p.outlined(r.x, r.y, r.w, r.h, r.h.min(r.w) * 0.5, fill, 1.0, if on { ACCENT } else { theme::BORDER });
    theme::centred(p, r, LABEL, label);
    hit(s, r, target);
}

fn strong(p: &mut Painter, s: &mut State, r: Rect, label: &str, live: bool, t: Bx) {
    let target = Target::Prepare(Prep::Find(t));
    let fill = if !live {
        theme::RAISED
    } else if s.pressed(target) {
        fade(ACCENT, 0xb0)
    } else {
        ACCENT
    };
    p.rect(r.x, r.y, r.w, r.h, r.h * 0.5, fill);
    let ink = if live { rgb(0x151329) } else { DIM };
    theme::centred(p, r, Style { colour: ink, ..LABEL }, label);
    hit(s, r, target);
}

fn pill_w(p: &Painter, label: &str) -> f32 {
    (p.text_width(LABEL, label) + 32.0).max(TOUCH)
}

/// Places pills left to right, a new row when one would not fit.
struct Flow {
    x0: f32,
    w: f32,
    x: f32,
    y: f32,
}

impl Flow {
    fn new(x: f32, y: f32, w: f32) -> Self {
        Flow { x0: x, w, x, y }
    }

    fn place(&mut self, w: f32) -> Rect {
        let w = w.min(self.w);
        if self.x > self.x0 && self.x + w > self.x0 + self.w {
            self.break_row();
        }
        let r = Rect::new(self.x, self.y, w, TOUCH);
        self.x += w + GAP;
        r
    }

    fn break_row(&mut self) {
        if self.x > self.x0 {
            self.x = self.x0;
            self.y += TOUCH + GAP;
        }
    }

    fn foot(&self) -> f32 {
        if self.x > self.x0 { self.y + TOUCH + GAP } else { self.y }
    }
}

fn inside(view: Rect, r: Rect) -> bool {
    r.y >= view.y - 0.5 && r.y + r.h <= view.y + view.h + 0.5
}

impl Prepare {
    fn key_of(&self, path: &str) -> Option<MusicKey> {
        self.pooled.get(path).and_then(|&k| self.pool[k].map.as_ref()).and_then(|m| m.key)
    }

    /// The rows the search, the chips and the sort let through, worked out again only when one of them, the
    /// marks, the library or the maps changed.
    pub(super) fn list_rows(&mut self, s: &State) {
        self.find.marks.ready_up();
        let at = (
            self.find.rev,
            self.find.marks.rev(),
            s.plays.rev,
            s.entries.len(),
            self.pooled.len(),
            self.picked.clone(),
        );
        if at == self.find.at {
            return;
        }
        self.find.at = at;
        let picked = self.picked.as_deref().and_then(|p| self.key_of(p));
        let chips = self.find.terms(picked);
        let typed = self.find.words.trim();
        let full = if typed.is_empty() { chips.clone() } else { format!("({typed}) {chips}") };
        let (expr, plain) = match Expr::parse(&full) {
            Ok(e) => {
                self.find.error = None;
                (e, Vec::new())
            }
            Err(e) => {
                self.find.error = Some(e.why);
                (Expr::parse(&chips).unwrap_or(Expr::All), fold(typed).split_whitespace().map(str::to_string).collect())
            }
        };
        let none: [Box<str>; 0] = [];
        let mut rows: Vec<(usize, f32, String)> = Vec::new();
        for (i, e) in s.entries.iter().enumerate() {
            let Some(path) = e.path() else { continue };
            if self.find.source.as_deref().is_some_and(|f| *e.folder != *f) {
                continue;
            }
            let path = path.to_string_lossy();
            let map = self.pooled.get(&*path).and_then(|&k| self.pool[k].map.as_deref());
            let mark = self.find.marks.get(&path);
            let status = if mark.is_some_and(|m| m.ready) {
                Status::Ready
            } else if map.is_some() {
                Status::Mapped
            } else {
                Status::Unmapped
            };
            let energy = mark.and_then(|m| m.energy).or(map.map(|m| (m.energy / 10).min(10)));
            let key = map.and_then(|m| m.key);
            let f = Facts {
                title: &e.title,
                artist: &e.artist,
                bpm: map.map(|m| m.bpm),
                key: key.and_then(|k| WheelKey::read(&k.camelot())),
                energy,
                rating: mark.and_then(|m| m.rating),
                plays: s.plays.count(&crate::state::key_of(e)),
                tags: mark.map_or(&none[..], |m| m.tags.as_slice()),
                status,
                ..Facts::default()
            };
            if !expr.matches(&f) {
                continue;
            }
            if !plain.is_empty() {
                let all = fold(&format!("{} {}", e.title, e.artist));
                if !plain.iter().all(|w| all.contains(w.as_str())) {
                    continue;
                }
            }
            let last = f32::MAX;
            let order = match self.find.sort {
                3 => f.bpm.unwrap_or(last),
                4 => f.key.map_or(last, |k| f32::from(k.num) * 2.0 + f32::from(u8::from(!k.minor))),
                5 => energy.map_or(last, |e| -f32::from(e)),
                6 => -f32::from(f.rating.unwrap_or(0)),
                7 => -(f.plays as f32),
                8 => map.map_or(last, |m| m.duration as f32),
                _ => 0.0,
            };
            let text = if self.find.sort == 2 { format!("{} {}", e.artist, e.title) } else { e.title.to_string() };
            rows.push((i, order, if self.find.sort == 0 { String::new() } else { fold(&text) }));
        }
        if self.find.sort > 0 {
            rows.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.cmp(&b.2)));
            if self.find.desc {
                rows.reverse();
            }
        }
        self.rows = rows.into_iter().map(|r| r.0).collect();
        // Every song listed here is one to map, an online song whose file came after the library's look too.
        crate::prepare::map::also(self.rows.iter().filter_map(|&i| s.entries[i].path()));
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
        self.rev += 1;
    }

    /// Sorted by fit, the rows follow their chemistry with the song picked, best first.
    pub(super) fn sort_by_fit(&mut self) {
        if self.find.sort != 0 || self.fit.iter().all(Option::is_none) {
            return;
        }
        let mut both: Vec<(usize, Option<f32>)> = self.rows.iter().copied().zip(self.fit.iter().copied()).collect();
        both.sort_by(|a, b| b.1.unwrap_or(-1.0).total_cmp(&a.1.unwrap_or(-1.0)));
        (self.rows, self.fit) = both.into_iter().unzip();
    }

    fn path_of(s: &State, row: usize) -> Option<String> {
        Some(s.entries.get(row)?.path()?.to_string_lossy().into_owned())
    }

    fn entry_of(s: &State, path: &str) -> Option<usize> {
        s.entries.iter().position(|e| e.path().is_some_and(|x| x.to_string_lossy() == path))
    }

    fn chosen_paths(&self) -> Vec<String> {
        let mut v: Vec<String> = self.find.chosen.iter().cloned().collect();
        v.sort_unstable();
        v
    }

    fn open_sheet(&mut self, paths: Vec<String>, quick: bool) {
        if !paths.is_empty() {
            self.find.sheet = Some(Sheet { paths, edit: Edit::default(), quick, scroll: 0.0 });
            self.find.open = None;
        }
    }

    fn shortlist(&mut self, paths: &[String]) {
        let n = paths.len();
        let added = self.find.marks.hold(paths, "shortlist");
        let one = if n == 1 { "1 song".to_string() } else { format!("{n} songs") };
        self.find.say(if added { format!("{one} on the shortlist") } else { format!("{one} off the shortlist") });
    }

    fn undo_marks(&mut self, back: bool) {
        let done = if back { self.find.marks.undo() } else { self.find.marks.redo() };
        if let Some(what) = done {
            self.find.say(format!("{} {what}", if back { "Undone:" } else { "Done again:" }));
        }
    }

    pub(super) fn find_press(&mut self, s: &mut State, b: Bx) {
        match b {
            Bx::Row(_) | Bx::Tray(_) => {
                let entry = match b {
                    Bx::Tray(k) => self.find.marks.shortlist().get(k).and_then(|p| Self::entry_of(s, p)),
                    _ => None,
                };
                self.find.touch = Some(Touch { on: b, went: (0.0, 0.0), sideways: None, held: false, entry });
            }
            Bx::Wipe => {
                self.find.words.clear();
                self.find.rev += 1;
            }
            Bx::Sort(n) => {
                let n = n.min(SORTS.len() as u8 - 1);
                if self.find.sort == n {
                    self.find.desc = !self.find.desc;
                } else {
                    (self.find.sort, self.find.desc) = (n, false);
                }
                self.find.open = None;
                self.find.rev += 1;
            }
            Bx::Hear(row) => {
                if let Some(path) = Self::path_of(s, row) {
                    let title = s.entries[row].title.to_string();
                    self.preview(s, path, title);
                }
            }
            Bx::Star(row, n) => self.rate(s, row, n),
            Bx::Chip(c) => self.find.open = if self.find.open == Some(c) { None } else { Some(c) },
            Bx::Choice(c, n) => {
                let folders = folders(s);
                self.find.choose(c, n, &folders);
            }
            Bx::Clear => {
                (
                    self.find.bpm,
                    self.find.key,
                    self.find.energy,
                    self.find.status,
                    self.find.tag,
                    self.find.source,
                    self.find.open,
                ) = (0, 0, 0, 0, None, None, None);
                self.find.rating = 0;
                self.find.rev += 1;
            }
            Bx::All => {
                self.find.selecting = true;
                self.find.chosen = self.rows.iter().filter_map(|&r| Self::path_of(s, r)).collect();
            }
            Bx::Shortlist => {
                let paths = self.chosen_paths();
                self.shortlist(&paths);
            }
            Bx::Edit => {
                let paths = self.chosen_paths();
                self.open_sheet(paths, false);
            }
            Bx::Done => {
                self.find.selecting = false;
                self.find.chosen.clear();
            }
            Bx::Undo => self.undo_marks(true),
            Bx::Redo => self.undo_marks(false),
            Bx::Energy(n) => {
                if let Some(sh) = &mut self.find.sheet {
                    sh.edit.energy = match n {
                        0 => None,
                        11 => Some(None),
                        e => Some(Some(e)),
                    };
                }
            }
            Bx::Rating(n) => {
                if let Some(sh) = &mut self.find.sheet {
                    sh.edit.rating = match n {
                        0 => None,
                        1..=5 => Some(Some(n)),
                        _ => Some(None),
                    };
                }
            }
            Bx::Ready(n) => {
                if let Some(sh) = &mut self.find.sheet {
                    sh.edit.ready = [None, Some(true), Some(false)][usize::from(n.min(2))];
                }
            }
            Bx::Tag(k) => {
                let tags = sheet_tags(&self.find.marks, self.find.sheet.as_ref());
                if let (Some(sh), Some(t)) = (&mut self.find.sheet, tags.get(usize::from(k))) {
                    sh.edit.cycle_tag(t);
                }
            }
            Bx::AddTag => {
                let t = tag_word(&self.find.tag_words);
                if let Some(sh) = &mut self.find.sheet
                    && !t.is_empty()
                {
                    sh.edit.drop.retain(|x| *x != t);
                    if !sh.edit.add.contains(&t) {
                        sh.edit.add.push(t);
                    }
                    self.find.tag_words.clear();
                }
            }
            Bx::Apply => {
                if let Some(sh) = self.find.sheet.take() {
                    let what: String =
                        if sh.paths.len() == 1 { "1 song".into() } else { format!("{} songs", sh.paths.len()) };
                    let n = self.find.marks.apply(&sh.paths, &sh.edit, &format!("edit of {what}"));
                    self.find.say(format!("{n} of {what} changed"));
                    self.find.typing = None;
                }
            }
            Bx::Cancel => {
                self.find.sheet = None;
                self.find.typing = None;
            }
            Bx::TrayOpen => self.find.tray_open = !self.find.tray_open,
            Bx::TraySet => self.shortlist_to_set(s),
            Bx::TrayChoose => {
                self.find.chosen = self.find.marks.shortlist().iter().cloned().collect();
                self.find.selecting = true;
                self.find.tray_open = false;
                self.section = SONGS;
            }
            Bx::TrayClear => {
                self.find.marks.clear_shortlist();
                self.find.tray_open = false;
                self.find.say("Shortlist cleared".into());
            }
            Bx::TrayDrop(k) => {
                if let Some(p) = self.find.marks.shortlist().get(k).cloned() {
                    self.shortlist(&[p]);
                }
            }
            Bx::Filters => {
                self.find.filters = !self.find.filters;
                self.find.open = None;
            }
            Bx::View(k) => {
                if let Some(v) = self.find.views().list.get(usize::from(k)).cloned() {
                    let same = self.find.words == v.query && !self.find.filtered();
                    self.find_press(s, Bx::Clear);
                    self.find.words = if same { String::new() } else { v.query };
                    self.find.rev += 1;
                }
            }
            Bx::SaveView => {
                let picked = self.picked.as_deref().and_then(|p| self.key_of(p));
                let q = self.find.query(picked);
                let views = self.find.views();
                let had = views.list.iter().find(|v| v.query == q).map(|v| v.name.clone());
                let say = match had {
                    Some(name) => {
                        views.remove(&name);
                        format!("Smart list {name} forgotten")
                    }
                    None if q.is_empty() => return,
                    None => {
                        let name: String = q.chars().take(28).collect();
                        views.put(&name, &q);
                        views.pin(&name, true);
                        format!("Kept as a smart list: {name}")
                    }
                };
                views.save();
                self.find.say(say);
            }
            Bx::Nothing => self.find.chosen.clear(),
            Bx::AddChosen => {
                let songs: Vec<_> = (self.chosen_paths().iter())
                    .filter_map(|p| Self::entry_of(s, p))
                    .filter_map(|i| Self::song_of(s, i))
                    .collect();
                let n = songs.len();
                for song in songs {
                    self.add(song, None);
                }
                let name = self.set().map_or(String::new(), |x| x.name.clone());
                self.find.say(format!("{n} songs added to {name}"));
            }
            Bx::MapChosen => {
                let paths: Vec<std::path::PathBuf> = (self.chosen_paths().into_iter())
                    .map(std::path::PathBuf::from)
                    .filter(|p| map::get(p).is_none())
                    .collect();
                let n = paths.len();
                if n > 0 {
                    map::want(paths);
                }
                self.find.say(if n == 0 {
                    "Every chosen song is mapped".into()
                } else {
                    format!("{n} songs to map, first in line")
                });
            }
            Bx::ReadyChosen => {
                let paths = self.chosen_paths();
                let all = paths.iter().all(|p| self.find.marks.get(p).is_some_and(|m| m.ready));
                let edit = Edit { ready: Some(!all), ..Edit::default() };
                let n = self.find.marks.apply(&paths, &edit, if all { "not ready" } else { "ready" });
                self.find.say(format!("{n} songs {}", if all { "no longer ready" } else { "ready to play" }));
            }
            Bx::Field | Bx::TagField | Bx::Sheet => {}
        }
    }

    /// A song's stars set by a press, or taken off when it already had that many; one step to undo.
    fn rate(&mut self, s: &State, row: usize, n: u8) {
        let Some(path) = Self::path_of(s, row) else { return };
        let had = self.find.marks.get(&path).and_then(|m| m.rating);
        let now = (n > 0 && had != Some(n)).then_some(n.min(5));
        let edit = Edit { rating: Some(now), ..Edit::default() };
        if self.find.marks.apply(std::slice::from_ref(&path), &edit, "stars") > 0 {
            let title = &s.entries[row].title;
            self.find.say(match now {
                Some(1) => format!("{title}: 1 star"),
                Some(n) => format!("{title}: {n} stars"),
                None => format!("{title}: stars taken off"),
            });
        }
    }

    /// Every shortlisted song goes to the end of the open set, which is made when there is none.
    fn shortlist_to_set(&mut self, s: &mut State) {
        let songs: Vec<_> = self
            .find
            .marks
            .shortlist()
            .iter()
            .filter_map(|p| Self::entry_of(s, p))
            .filter_map(|i| Self::song_of(s, i))
            .collect();
        let n = songs.len();
        for song in songs {
            self.add(song, None);
        }
        let name = self.set().map_or(String::new(), |x| x.name.clone());
        s.toast = Some((format!("{n} shortlisted songs added to {name}"), crate::clock::now()));
        self.find.tray_open = false;
    }

    pub(super) fn find_hold(&mut self, b: Bx, s: &State) {
        let Bx::Row(row) = b else { return };
        let Some(t) = &mut self.find.touch else { return };
        if t.sideways.is_some() {
            return;
        }
        t.held = true;
        self.find.selecting = true;
        if let Some(p) = Self::path_of(s, row) {
            self.find.chosen.insert(p);
        }
    }

    pub(super) fn find_drag(&mut self, b: Bx, x: f32, y: f32, delta: (f32, f32)) {
        if let Bx::Sheet | Bx::Energy(_) | Bx::Ready(_) | Bx::Rating(_) | Bx::Tag(_) = b {
            if let Some(sh) = &mut self.find.sheet {
                sh.scroll = (sh.scroll - delta.1).max(0.0);
            }
            return;
        }
        if let Some(c) = &mut self.carry {
            c.1 = (x, y);
            return;
        }
        let Some(t) = &mut self.find.touch else {
            self.scroll[0] = (self.scroll[0] - delta.1).max(0.0);
            return;
        };
        t.went.0 += delta.0;
        t.went.1 += delta.1;
        if t.sideways.is_none() && !t.held {
            let (dx, dy) = (t.went.0.abs(), t.went.1.abs());
            if dx > 10.0 && dx > dy * 1.5 {
                t.sideways = Some(true);
            } else if dy > 10.0 || dx > 10.0 {
                t.sideways = Some(false);
            }
        }
        match (t.on, t.sideways) {
            (Bx::Tray(_), Some(_)) => {
                self.carry = t.entry.map(|e| (e, (x, y)));
                self.find.touch = None;
            }
            (Bx::Row(_), Some(false)) => self.scroll[0] = (self.scroll[0] - delta.1).max(0.0),
            _ => {}
        }
    }

    /// A finger lifted from a row or a tray song: a tap opens or chooses it, a swipe far enough acts.
    pub(super) fn find_release(&mut self, s: &mut State) -> bool {
        let Some(t) = self.find.touch.take() else { return false };
        match (t.on, t.sideways) {
            (Bx::Row(row), Some(true)) if t.went.0.abs() >= SWIPE => {
                let Some(path) = Self::path_of(s, row) else { return true };
                if t.went.0 > 0.0 {
                    self.shortlist(&[path]);
                } else {
                    self.open_sheet(vec![path], true);
                }
            }
            (Bx::Row(row), None) if !t.held => {
                if self.find.selecting {
                    if let Some(p) = Self::path_of(s, row)
                        && !self.find.chosen.remove(&p)
                    {
                        self.find.chosen.insert(p);
                    }
                } else {
                    self.press(s, Prep::Row(row));
                }
            }
            (Bx::Tray(k), None) => {
                if let Some(row) = self.find.marks.shortlist().get(k).and_then(|p| Self::entry_of(s, p)) {
                    self.press(s, Prep::Row(row));
                }
            }
            _ => {}
        }
        true
    }

    /// Keys of the songs list: pages and ends move the cursor, Space hears it, 0 to 5 give it stars, / searches,
    /// Ctrl+Z and Ctrl+Y walk the marks' history, Escape ends a choice or the sheet.
    pub(super) fn find_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        let at = self.rows.get(self.cursor).copied();
        let page = self.find.page.max(1);
        let last = self.rows.len().saturating_sub(1);
        let free = self.find.typing.is_none() && self.find.sheet.is_none();
        match key {
            Key::Char('/') | Key::Char('f') if free && (m.ctrl || key == Key::Char('/')) => {
                self.find.typing = Some(Typing::Search);
                s.caret.at = self.find.words.chars().count();
            }
            Key::Space if free && !m.ctrl => {
                if let Some(row) = at {
                    self.find_press(s, Bx::Hear(row));
                }
            }
            Key::Char(c @ '0'..='5') if free && !m.ctrl && !m.alt => {
                if let Some(row) = at {
                    self.rate(s, row, c as u8 - b'0');
                }
            }
            Key::Home | Key::End | Key::PageUp | Key::PageDown if free => {
                let k = match key {
                    Key::Home => 0,
                    Key::End => usize::MAX,
                    Key::PageUp => self.cursor.saturating_sub(page),
                    _ => self.cursor + page,
                };
                if let Some(&row) = self.rows.get(k.min(last)) {
                    self.press(s, Prep::Row(row));
                    self.find.follow = true;
                }
            }
            Key::Char('z') if m.ctrl => self.undo_marks(!m.shift),
            Key::Char('y') if m.ctrl => self.undo_marks(false),
            Key::Escape if self.find.sheet.is_some() => self.find.sheet = None,
            Key::Escape if self.find.selecting => {
                self.find.selecting = false;
                self.find.chosen.clear();
            }
            Key::Escape if self.find.open.is_some() => self.find.open = None,
            _ => return false,
        }
        true
    }

    /// The songs list with its search box, chips, choices and the bar of what is chosen.
    pub(super) fn songs(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.areas[0] = r;
        hit(s, r, Target::Prepare(Prep::List));
        let mut flow = Flow::new(r.x + GAP, r.y + GAP, r.w - 2.0 * GAP);
        // A phone, or a list narrowed by the song's pane, has no room for every chip beside the box.
        let phone = self.desk.touch || r.w < 900.0;
        let field = flow.place((r.w * 0.28).clamp(240.0, 400.0));
        self.field(p, s, field);
        let pills = |f: &Finder, c: Chip, name: &str| {
            let (w, on) = f.chip_words(c, name);
            (w, on || f.open == Some(c), Bx::Chip(c))
        };
        let mut chips: Pills = vec![pills(&self.find, Chip::Sort, "SORT")];
        // Folded, the filter chips wait behind FILTERS and come on a row of their own.
        let on = CHIPS.iter().filter(|&&(c, name)| c != Chip::Sort && self.find.chip_words(c, name).1).count();
        if phone {
            let words = if on > 0 { format!("FILTERS {on}") } else { "FILTERS".to_string() };
            chips.push((words, self.find.filters || on > 0, Bx::Filters));
        }
        let rest: Pills = CHIPS.iter().skip(1).map(|&(c, name)| pills(&self.find, c, name)).collect();
        if !phone {
            chips.extend(rest.iter().cloned());
        }
        if self.find.filtered() {
            chips.push(("CLEAR".into(), false, Bx::Clear));
        }
        if !self.find.selecting && !self.rows.is_empty() {
            chips.push(("CHOOSE".into(), false, Bx::All));
        }
        for (label, on, t) in &chips {
            let at = flow.place(pill_w(p, label));
            pill(p, s, at, label, *on, *t);
        }
        if phone && self.find.filters {
            flow.break_row();
            for (label, on, t) in &rest {
                let at = flow.place(pill_w(p, label));
                pill(p, s, at, label, *on, *t);
            }
        }
        let mut y = flow.foot();
        if let Some(c) = self.find.open {
            let folders = folders(s);
            let (all, at) = self.find.choices(c, &folders);
            p.rect(r.x, y - 2.0, r.w, 1.0, 0.0, theme::SEPARATOR);
            let mut f = Flow::new(r.x + GAP, y + GAP, r.w - 2.0 * GAP);
            for (k, w) in all.iter().enumerate() {
                let rr = f.place(pill_w(p, w));
                pill(p, s, rr, w, k == usize::from(at), Bx::Choice(c, k as u16));
            }
            if c == Chip::Tag && all.len() == 1 {
                let rr = f.place(r.w - 2.0 * GAP);
                p.text_in(rr.x, rr.y + 30.0, rr.w, LINE, "No tags yet: swipe a song left to tag it.");
            }
            y = f.foot();
        } else if !phone || self.find.filters {
            y = self.smart_lists(p, s, Rect::new(r.x, y, r.w, 0.0));
        }
        if self.find.selecting {
            y = self.chosen_bar(p, s, Rect::new(r.x, y, r.w, 0.0));
        }
        let said = self.find.said.clone().filter(|(_, at)| crate::clock::elapsed(*at) < SAID);
        let list = Rect::new(r.x, y, r.w, (r.y + r.h - y).max(0.0));
        self.rows_in(p, s, list);
        if let Some((words, _)) = said {
            let b = Rect::new(r.x + GAP, r.y + r.h - TOUCH - 2.0 * GAP, r.w - 2.0 * GAP, TOUCH + GAP);
            p.rect(b.x, b.y, b.w, b.h, 12.0, theme::MENU);
            let uw = pill_w(p, "UNDO");
            p.text_in(b.x + 16.0, b.y + 33.0, b.w - uw - 40.0, LABEL, &words);
            if self.find.marks.last().is_some() {
                pill(p, s, Rect::new(b.x + b.w - uw - 4.0, b.y + 4.0, uw, TOUCH), "UNDO", false, Bx::Undo);
            }
        }
    }

    fn field(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let typing = self.find.typing == Some(Typing::Search);
        let edge = if typing { ACCENT } else { theme::BORDER };
        p.outlined(r.x, r.y, r.w, r.h, r.h * 0.5, theme::WELL, 1.0, edge);
        let (gx, gy) = (r.x + 22.0, r.y + r.h * 0.5 - 1.0);
        let ink = if typing { ACCENT } else { DIM };
        p.outlined(gx - 6.0, gy - 6.0, 12.0, 12.0, 6.0, 0, 1.5, ink);
        p.line((gx + 4.5, gy + 4.5), (gx + 8.5, gy + 8.5), 1.5, ink);
        hit(s, r, Target::Prepare(Prep::Find(Bx::Field)));
        let (tx, base) = (r.x + 40.0, r.y + r.h * 0.5 + 5.0);
        let wipe = if self.find.words.is_empty() { 0.0 } else { TOUCH };
        let count = match &self.find.error {
            Some(_) => "plain words".to_string(),
            None => format!("{}", self.rows.len()),
        };
        let cw = p.text_width(LINE, &count);
        let room = r.w - 40.0 - wipe - cw - 16.0;
        if self.find.words.is_empty() {
            let long = "Search, or bpm:124 key:8A~";
            let hint = if p.text_width(TITLE, long) <= room { long } else { "Search" };
            p.text_in(tx, base, room, Style { colour: theme::FAINT, ..TITLE }, hint);
        } else {
            let w = p.text_in(tx, base, room, TITLE, &self.find.words);
            if typing {
                let at: String = self.find.words.chars().take(s.caret.at).collect();
                let cx = tx + p.text_width(TITLE, &at).min(w);
                p.rect(cx + 1.0, base - 13.0, 1.5, 17.0, 0.0, ACCENT);
            }
            let wr = Rect::new(r.x + r.w - TOUCH, r.y, TOUCH, r.h);
            p.line((wr.x + 18.0, wr.y + 18.0), (wr.x + 30.0, wr.y + 30.0), 1.8, DIM);
            p.line((wr.x + 30.0, wr.y + 18.0), (wr.x + 18.0, wr.y + 30.0), 1.8, DIM);
            hit(s, wr, Target::Prepare(Prep::Find(Bx::Wipe)));
        }
        if typing && self.find.words.is_empty() {
            p.rect(tx + 1.0, base - 13.0, 1.5, 17.0, 0.0, ACCENT);
        }
        let ink = if self.find.error.is_some() { AMBER } else { DIM };
        p.text(r.x + r.w - wipe - cw - 14.0, base, Style { colour: ink, ..LINE }, &count);
    }

    /// The smart lists in a row, the one shown lit, and a way to keep what is searched as one more.
    fn smart_lists(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        let picked = self.picked.as_deref().and_then(|p| self.key_of(p));
        let now = self.find.query(picked);
        let plain = !self.find.filtered();
        let words = self.find.words.clone();
        let views: Vec<(String, bool)> =
            self.find.views().list.iter().map(|v| (v.name.clone(), plain && v.query == words)).collect();
        let mut f = Flow::new(r.x + GAP, r.y, r.w - 2.0 * GAP);
        let head = "SMART LISTS";
        let hr = f.place(p.text_width(look::HEAD, head) + GAP);
        p.text(hr.x + 4.0, hr.y + hr.h * 0.5 + 4.0, look::HEAD, head);
        let kept = views.iter().any(|v| v.1) || self.find.views().list.iter().any(|v| v.query == now);
        for (k, (name, on)) in views.iter().enumerate() {
            let at = f.place(pill_w(p, name));
            pill(p, s, at, name, *on, Bx::View(k as u8));
        }
        if !now.is_empty() {
            let label = if kept { "FORGET" } else { "+ KEEP SEARCH" };
            let at = f.place(pill_w(p, label));
            pill(p, s, at, label, false, Bx::SaveView);
        }
        f.foot()
    }

    fn chosen_bar(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        p.rect(r.x, r.y, r.w, 1.0, 0.0, theme::SEPARATOR);
        let mut f = Flow::new(r.x + GAP, r.y + GAP, r.w - 2.0 * GAP);
        let n = self.find.chosen.len();
        let words = format!("{n} CHOSEN");
        let lr = f.place(p.text_width(LABEL, &words) + 16.0);
        p.text(lr.x + 4.0, lr.y + 30.0, Style { colour: ACCENT, ..LABEL }, &words);
        let every = n > 0 && n >= self.rows.len();
        let all = if every { ("NONE", Bx::Nothing) } else { ("ALL", Bx::All) };
        let ready = n > 0 && self.find.chosen.iter().all(|p| self.find.marks.get(p).is_some_and(|m| m.ready));
        let mut items = vec![
            all,
            ("EDIT", Bx::Edit),
            ("TO SET", Bx::AddChosen),
            ("SHORTLIST", Bx::Shortlist),
            (if ready { "NOT READY" } else { "READY" }, Bx::ReadyChosen),
            ("MAP", Bx::MapChosen),
        ];
        if self.find.marks.last().is_some() {
            items.push(("UNDO", Bx::Undo));
        }
        if self.find.marks.can_redo() {
            items.push(("REDO", Bx::Redo));
        }
        items.push(("DONE", Bx::Done));
        for (label, t) in items {
            let rr = f.place(pill_w(p, label));
            if t == Bx::Edit {
                strong(p, s, rr, label, n > 0, t);
            } else {
                pill(p, s, rr, label, false, t);
            }
        }
        f.foot()
    }

    fn rows_in(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        if self.rows.is_empty() {
            let (title, say) = if s.entries.is_empty() {
                ("No songs yet", "Add a music folder in settings; each song is then mapped here.")
            } else {
                ("Nothing matches", "Loosen the search or a chip; CLEAR takes every chip off.")
            };
            return empty(p, r, title, say);
        }
        let phone = self.desk.touch;
        let inner = Rect::new(r.x + GAP, r.y, r.w - 2.0 * GAP, r.h);
        let lead = if self.find.selecting { 34.0 } else { 0.0 } + 12.0 + 44.0 + 8.0 + HEAR + 10.0;
        let cols = columns(inner.w - lead);
        // A phone sorts with the SORT chip; its rows want the height more than heads.
        let head = if phone { 0.0 } else { 30.0 };
        if head > 0.0 {
            self.heads(p, s, Rect::new(inner.x, inner.y, inner.w, head), lead, &cols);
        }
        let r = Rect::new(r.x, r.y + head, r.w, (r.h - head).max(0.0));
        let rh = if r.w < WIDE { 68.0 } else { 54.0 };
        self.find.page = ((r.h / rh) as usize).max(1);
        let most = (self.rows.len() as f32 * rh - r.h + GAP).max(0.0);
        if std::mem::take(&mut self.find.follow) {
            let top = self.cursor as f32 * rh;
            self.scroll[0] = self.scroll[0].min(top).max(top + rh - r.h + GAP);
        }
        self.scroll[0] = self.scroll[0].clamp(0.0, most);
        let first = (self.scroll[0] / rh) as usize;
        let count = (r.h / rh) as usize + 2;
        let swiped = self.find.touch.filter(|t| t.sideways == Some(true));
        let heard = self.track.heard.as_ref().map(|h| h.of.clone());
        for k in first..(first + count).min(self.rows.len()) {
            let row = self.rows[k];
            let y = r.y + k as f32 * rh - self.scroll[0];
            if y < r.y - 0.5 {
                continue;
            }
            // Nothing clips, so a row that would hang past the foot waits until it fits.
            if y + rh > r.y + r.h + 0.5 {
                break;
            }
            let slot = Rect::new(r.x + GAP, y + 2.0, r.w - 2.0 * GAP, rh - 4.0);
            let slide = swiped.filter(|t| t.on == Bx::Row(row)).map_or(0.0, |t| t.went.0.clamp(-slot.w, slot.w));
            let e = s.entries[row].clone();
            let path = e.path().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            if slide != 0.0 {
                let right = slide > 0.0;
                let ready = slide.abs() >= SWIPE;
                let colour = if right { GREEN } else { BLUE };
                p.rect(slot.x, slot.y, slot.w, slot.h, 10.0, fade(colour, if ready { 0xd0 } else { 0x50 }));
                let words = match (right, self.find.marks.listed(&path)) {
                    (true, true) => "OFF THE SHORTLIST",
                    (true, false) => "SHORTLIST",
                    (false, _) => "TAG",
                };
                let ww = p.text_width(LABEL, words);
                let wx = if right { slot.x + 16.0 } else { slot.x + slot.w - ww - 16.0 };
                p.text(wx, slot.y + slot.h * 0.5 + 5.0, LABEL, words);
            }
            let b = Rect::new(slot.x + slide, slot.y, slot.w, slot.h);
            let chosen = self.find.chosen.contains(&path);
            let on = self.picked.as_deref() == Some(path.as_str());
            let fill = if on {
                fade(ACCENT, 0x30)
            } else if chosen {
                fade(ACCENT, 0x16)
            } else if k == self.cursor {
                theme::PRESSED
            } else if k % 2 == 1 {
                fade(theme::PANEL, 0xc0)
            } else {
                theme::PANEL
            };
            p.rect(b.x, b.y, b.w, b.h, 10.0, fill);
            if on {
                p.rect(b.x, b.y + 8.0, 3.0, b.h - 16.0, 1.5, ACCENT);
            }
            if self.find.marks.listed(&path) {
                p.rect(b.x + b.w - 5.0, b.y + 10.0, 3.0, b.h - 20.0, 1.5, GREEN);
            }
            hit(s, slot, Target::Prepare(Prep::Find(Bx::Row(row))));
            let mut x = b.x + 12.0;
            if self.find.selecting {
                let c = Rect::new(x, b.y + (b.h - 24.0) * 0.5, 24.0, 24.0);
                p.outlined(c.x, c.y, c.w, c.h, 12.0, if chosen { ACCENT } else { 0 }, 1.5, ACCENT);
                if chosen {
                    p.line((c.x + 6.0, c.y + 12.5), (c.x + 10.5, c.y + 17.0), 2.0, rgb(0x151329));
                    p.line((c.x + 10.5, c.y + 17.0), (c.x + 18.0, c.y + 8.0), 2.0, rgb(0x151329));
                }
                x += 34.0;
            }
            let fig = Rect::new(x, b.y + (b.h - 28.0) * 0.5, 44.0, 28.0);
            figure(p, fig, self.fit.get(k).copied().flatten());
            let hr = Rect::new(fig.x + fig.w + 8.0, b.y + (b.h - HEAR) * 0.5, HEAR, HEAR);
            hear_button(p, s, hr, heard.as_deref() == Some(path.as_str()), Bx::Hear(row));
            let tx = hr.x + hr.w + 10.0;
            let full = self.pooled.get(&path).and_then(|&q| self.pool[q].map.clone());
            let mark = self.find.marks.get(&path).cloned();
            let energy = mark.as_ref().and_then(|m| m.energy).or(full.as_ref().map(|m| (m.energy / 10).min(10)));
            let rating = mark.as_ref().and_then(|m| m.rating).unwrap_or(0);
            let text_w = (b.x + b.w - tx - cols.iter().map(|c| c.w).sum::<f32>() - 8.0).max(40.0);
            p.text_in(tx, b.y + b.h * 0.5 - 3.0, text_w, TITLE, &e.title);
            let mut second = e.artist.to_string();
            if !cols.iter().any(|c| c.sort == 4) {
                let stars = if rating > 0 { format!("  {rating}/5") } else { String::new() };
                second += &match &full {
                    Some(m) => format!(
                        "  ·  {}  {:.0}{}{stars}",
                        m.key.map_or("-".into(), MusicKey::wheel),
                        m.bpm,
                        energy.map_or(String::new(), |e| format!("  E{e}"))
                    ),
                    None => "  ·  not mapped yet".into(),
                };
            }
            if let Some(m) = &mark
                && !m.tags.is_empty()
            {
                let more = m.tags.len().saturating_sub(2);
                second += "  ·  ";
                second += &m.tags.iter().take(2).map(|x| format!("#{x}")).collect::<Vec<_>>().join(" ");
                if more > 0 {
                    second += &format!(" +{more}");
                }
            }
            let ready = mark.as_ref().is_some_and(|m| m.ready);
            let rw = if ready { p.text_width(TAG, "READY") + 14.0 } else { 0.0 };
            if ready {
                let tw = p.text_width(TITLE, &e.title).min(text_w - rw - 8.0);
                let rr = Rect::new(tx + tw + 8.0, b.y + b.h * 0.5 - 17.0, rw, 16.0);
                p.rect(rr.x, rr.y, rr.w, rr.h, 8.0, fade(GREEN, 0x30));
                theme::centred(p, rr, Style { colour: GREEN, ..TAG }, "READY");
            }
            p.text_in(tx, b.y + b.h * 0.5 + 15.0, text_w, LINE, &second);
            let mut cx = b.x + b.w - cols.iter().map(|c| c.w).sum::<f32>();
            for c in &cols {
                let cell = Rect::new(cx, b.y, c.w, b.h);
                cx += c.w;
                let mid = Rect::new(cell.x + 4.0, cell.y + (cell.h - 22.0) * 0.5, cell.w - 12.0, 22.0);
                match c.sort {
                    4 => look::key_badge(
                        p,
                        Rect::new(mid.x, mid.y, mid.w.min(48.0), mid.h),
                        full.as_ref().and_then(|m| m.key),
                    ),
                    3 => {
                        let w = full.as_ref().map_or("-".into(), |m| format!("{:.0}", m.bpm));
                        p.text_in(mid.x, mid.y + 16.0, mid.w, Style { colour: TEXT, ..LINE }, &w);
                    }
                    5 => look::energy_bar(p, mid, energy),
                    6 => {
                        let step = (mid.w / 5.0).min(15.0);
                        look::stars(p, (mid.x, mid.y + 11.0), step, rating, true);
                        if !phone {
                            for n in 1..=5u8 {
                                let sr = Rect::new(mid.x + step * f32::from(n - 1), cell.y, step, cell.h);
                                hit(s, sr, Target::Prepare(Prep::Find(Bx::Star(row, n))));
                            }
                        }
                    }
                    7 => {
                        let n = s.plays.count(&crate::state::key_of(&e));
                        let w = if n == 0 { "-".to_string() } else { n.to_string() };
                        p.text_in(
                            mid.x,
                            mid.y + 16.0,
                            mid.w,
                            Style { colour: if n == 0 { theme::FAINT } else { TEXT }, ..LINE },
                            &w,
                        );
                    }
                    8 => {
                        let w = full.as_ref().map_or("-".into(), |m| {
                            let t = m.duration.max(0.0) as u32;
                            format!("{}:{:02}", t / 60, t % 60)
                        });
                        p.text_in(mid.x, mid.y + 16.0, mid.w, LINE, &w);
                    }
                    _ => {
                        let mr = Rect::new(cell.x + 4.0, b.y + 9.0, cell.w - 14.0, b.h - 18.0);
                        match self.mini(&path) {
                            Some(mini) if full.is_some() => miniature(p, &mini, mr),
                            _ => theme::centred(p, mr, Style { colour: theme::FAINT, ..LINE }, "not mapped yet"),
                        }
                    }
                }
            }
        }
    }

    /// The heads over the list's columns; each sorts by itself and turns the order round when pressed again.
    fn heads(&mut self, p: &mut Painter, s: &mut State, r: Rect, lead: f32, cols: &[Col]) {
        p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, theme::SEPARATOR);
        let cell = |p: &mut Painter, s: &mut State, c: Rect, words: &str, sort: u8| {
            let on = self.find.sort == sort;
            let st = Style { colour: if on { ACCENT } else { theme::DIM }, ..look::HEAD };
            let w = p.text_width(st, words);
            p.text(c.x + 4.0, c.y + c.h * 0.5 + 4.0, st, words);
            if on && sort > 0 {
                let (ax, ay) = (c.x + 4.0 + w + 9.0, c.y + c.h * 0.5);
                let tip = if self.find.desc { 3.0 } else { -3.0 };
                p.tri([(ax - 4.0, ay - tip), (ax + 4.0, ay - tip), (ax, ay + tip)], 0.5, ACCENT);
            }
            if sort != NO_SORT {
                hit(s, c, Target::Prepare(Prep::Find(Bx::Sort(sort))));
            }
        };
        cell(p, s, Rect::new(r.x + lead - HEAR - 18.0 - 44.0, r.y, 52.0, r.h), "FIT", 0);
        let end = r.x + r.w - cols.iter().map(|c| c.w).sum::<f32>();
        let tw = p.text_width(look::HEAD, "TITLE") + 28.0;
        cell(p, s, Rect::new(r.x + lead - 4.0, r.y, tw, r.h), "TITLE", 1);
        cell(p, s, Rect::new(r.x + lead - 4.0 + tw, r.y, (end - r.x - lead - tw).clamp(0.0, 90.0), r.h), "ARTIST", 2);
        let mut x = end;
        for c in cols {
            cell(p, s, Rect::new(x, r.y, c.w, r.h), c.head, c.sort);
            x += c.w;
        }
    }

    /// The shortlist tray along the foot of every section, and the songs on it when opened.
    pub(super) fn tray(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let n = self.find.marks.shortlist().len();
        p.rect(r.x, r.y, r.w, r.h, 0.0, theme::PANEL);
        p.rect(r.x, r.y, r.w, 1.0, 0.0, theme::SEPARATOR);
        let y = r.y + (r.h - TOUCH) * 0.5;
        let label = format!("SHORTLIST {n}");
        let lw = pill_w(p, &label);
        pill(p, s, Rect::new(r.x + GAP, y, lw, TOUCH), &label, self.find.tray_open, Bx::TrayOpen);
        let sw = pill_w(p, "TO SET");
        strong(p, s, Rect::new(r.x + r.w - GAP - sw, y, sw, TOUCH), "TO SET", true, Bx::TraySet);
        let mut x = r.x + GAP * 2.0 + lw;
        let end = r.x + r.w - GAP * 2.0 - sw;
        for (k, path) in self.find.marks.shortlist().to_vec().iter().enumerate() {
            let title = Self::entry_of(s, path).map_or_else(|| path.clone(), |i| s.entries[i].title.to_string());
            let w = (p.text_width(LABEL, &title) + 32.0).clamp(TOUCH * 2.0, 200.0);
            if x + w > end {
                let more = format!("+{}", n - k);
                p.text(x, y + 30.0, Style { colour: DIM, ..LABEL }, &more);
                break;
            }
            let b = Rect::new(x, y, w, TOUCH);
            let t = Target::Prepare(Prep::Find(Bx::Tray(k)));
            p.rect(b.x, b.y, b.w, b.h, 12.0, if s.pressed(t) { theme::PRESSED } else { fade(GREEN, 0x26) });
            p.text_in(b.x + 14.0, b.y + 30.0, b.w - 28.0, LABEL, &title);
            hit(s, b, t);
            x += w + GAP;
        }
    }

    /// The shortlist opened over the section above the tray: each song, taken off with its cross.
    pub(super) fn tray_list(&mut self, p: &mut Painter, s: &mut State, room: Rect) {
        p.layer();
        let n = self.find.marks.shortlist().len();
        let rh = 56.0;
        let h = ((n as f32) * rh + TOUCH + 3.0 * GAP).min(room.h * 0.7).round();
        let w = if room.w < 700.0 { room.w } else { room.w.min(520.0) };
        let r = Rect::new(room.x, room.y + room.h - h, w, h);
        p.glass(r.x, r.y, r.w, r.h, 14.0, fade(theme::PANEL, 0xf0), 0, 1.0);
        hit(s, r, Target::Prepare(Prep::Find(Bx::Sheet)));
        let mut f = Flow::new(r.x + GAP, r.y + GAP, r.w - 2.0 * GAP);
        for (label, t) in [("CHOOSE THESE", Bx::TrayChoose), ("CLEAR", Bx::TrayClear)] {
            let rr = f.place(pill_w(p, label));
            pill(p, s, rr, label, false, t);
        }
        let mut y = f.foot();
        for (k, path) in self.find.marks.shortlist().to_vec().iter().enumerate() {
            if y + rh > r.y + r.h {
                break;
            }
            let (title, artist) = Self::entry_of(s, path).map_or((path.clone(), String::new()), |i| {
                (s.entries[i].title.to_string(), s.entries[i].artist.to_string())
            });
            p.text_in(r.x + 16.0, y + 24.0, r.w - 80.0, TITLE, &title);
            p.text_in(r.x + 16.0, y + 44.0, r.w - 80.0, LINE, &artist);
            let x = Rect::new(r.x + r.w - TOUCH - GAP, y + (rh - TOUCH) * 0.5, TOUCH, TOUCH);
            let t = Target::Prepare(Prep::Find(Bx::TrayDrop(k)));
            p.rect(x.x, x.y, x.w, x.h, TOUCH * 0.5, if s.pressed(t) { theme::PRESSED } else { theme::RAISED });
            p.line((x.x + 18.0, x.y + 18.0), (x.x + 30.0, x.y + 30.0), 1.8, TEXT);
            p.line((x.x + 30.0, x.y + 18.0), (x.x + 18.0, x.y + 30.0), 1.8, TEXT);
            hit(s, x, t);
            y += rh;
        }
    }

    /// The edit sheet over the whole view: every value as the chosen songs have it, mixed where they differ,
    /// and how many the change would touch.
    pub(super) fn edit_sheet(&mut self, p: &mut Painter, s: &mut State, room: Rect) {
        let Some(sh) = self.find.sheet.clone() else { return };
        p.layer();
        p.rect(room.x, room.y, room.w, room.h, 0.0, fade(rgb(0x000000), 0x80));
        let phone = room.w < 700.0;
        let w = if phone { room.w } else { room.w.min(720.0) };
        let h = if phone { (room.h * 0.86).round() } else { (room.h - 48.0).min(640.0) };
        let r = Rect::new(room.x + (room.w - w) * 0.5, room.y + room.h - h - if phone { 0.0 } else { 24.0 }, w, h);
        p.glass(r.x, r.y, r.w, r.h, 16.0, fade(theme::PANEL, 0xf4), 0, 1.0);
        hit(s, room, Target::Prepare(Prep::Find(Bx::Sheet)));
        let now = self.find.marks.summary(&sh.paths);
        let title = match (sh.quick, sh.paths.len()) {
            (true, _) | (_, 1) => {
                let name = Self::entry_of(s, &sh.paths[0]).map_or(String::new(), |i| s.entries[i].title.to_string());
                format!("Tag \"{name}\"")
            }
            (_, n) => format!("Edit {n} songs"),
        };
        let cw = pill_w(p, "CANCEL");
        p.text_in(r.x + 20.0, r.y + 34.0, r.w - cw - 40.0, Style { px: 18.0, ..TITLE }, &title);
        pill(p, s, Rect::new(r.x + r.w - cw - GAP, r.y + GAP, cw, TOUCH), "CANCEL", false, Bx::Cancel);
        let foot = TOUCH + 2.0 * GAP + 24.0;
        let view = Rect::new(r.x, r.y + TOUCH + 2.0 * GAP, r.w, r.h - TOUCH - 2.0 * GAP - foot);
        let top = view.y - sh.scroll;
        let mut f = Flow::new(r.x + 16.0, top, r.w - 32.0);
        let heading = |p: &mut Painter, f: &mut Flow, words: &str| {
            f.break_row();
            if inside(view, Rect::new(f.x, f.y, 10.0, 26.0)) {
                p.text(f.x, f.y + 18.0, Style { colour: DIM, ..LABEL }, words);
            }
            f.y += 28.0;
        };
        let tags = sheet_tags(&self.find.marks, Some(&sh));
        let mut parts: Vec<(String, Pills)> = Vec::new();
        let tag_items: Pills = tags
            .iter()
            .enumerate()
            .map(|(k, t)| {
                let has = now.tags.iter().find(|x| x.0 == *t).map_or(0, |x| x.1);
                let words = match sh.edit.tag(t) {
                    Some(true) => format!("+ {t}"),
                    Some(false) => format!("- {t}"),
                    None if has == 0 => t.to_string(),
                    None if has == now.songs => format!("{t}  all"),
                    None => format!("{t}  {has}/{}", now.songs),
                };
                (words, sh.edit.tag(t).is_some(), Bx::Tag(k as u16))
            })
            .collect();
        let tag_head = if tags.is_empty() { "TAGS  none yet: type one below".to_string() } else { "TAGS".to_string() };
        let energy_now = match now.energy {
            Across::Mixed => "mixed".to_string(),
            Across::Same(Some(e)) => e.to_string(),
            Across::Same(None) => "measured".to_string(),
        };
        let energy: Pills = std::iter::once(("KEEP".to_string(), sh.edit.energy.is_none(), Bx::Energy(0)))
            .chain((1..=10).map(|e| (e.to_string(), sh.edit.energy == Some(Some(e)), Bx::Energy(e))))
            .chain(std::iter::once(("MEASURED".to_string(), sh.edit.energy == Some(None), Bx::Energy(11))))
            .collect();
        let ready_now = match now.ready {
            Across::Mixed => "mixed",
            Across::Same(true) => "yes",
            Across::Same(false) => "no",
        };
        let ready = vec![
            ("KEEP".to_string(), sh.edit.ready.is_none(), Bx::Ready(0)),
            ("READY".to_string(), sh.edit.ready == Some(true), Bx::Ready(1)),
            ("NOT READY".to_string(), sh.edit.ready == Some(false), Bx::Ready(2)),
        ];
        let stars_now = match now.rating {
            Across::Mixed => "mixed".to_string(),
            Across::Same(Some(n)) => n.to_string(),
            Across::Same(None) => "none".to_string(),
        };
        let stars: Pills = std::iter::once(("KEEP".to_string(), sh.edit.rating.is_none(), Bx::Rating(0)))
            .chain((1..=5).map(|n| (n.to_string(), sh.edit.rating == Some(Some(n)), Bx::Rating(n))))
            .chain(std::iter::once(("NONE".to_string(), sh.edit.rating == Some(None), Bx::Rating(6))))
            .collect();
        parts.push((tag_head, tag_items));
        let rest = [
            (format!("STARS  now {stars_now}"), stars),
            (format!("ENERGY  now {energy_now}"), energy),
            (format!("READY  now {ready_now}"), ready),
        ];
        if sh.quick {
            parts.extend(rest);
        } else {
            parts.splice(0..0, rest);
        }
        for (head, items) in &parts {
            heading(p, &mut f, head);
            for (label, on, t) in items {
                let rr = f.place(pill_w(p, label));
                if inside(view, rr) {
                    pill(p, s, rr, label, *on, *t);
                }
            }
            if head.starts_with("TAGS") {
                f.break_row();
                let typing = self.find.typing == Some(Typing::Tag);
                let aw = pill_w(p, "ADD TAG");
                let fr = f.place((f.w - aw - GAP).min(360.0));
                if inside(view, fr) {
                    p.outlined(
                        fr.x,
                        fr.y,
                        fr.w,
                        fr.h,
                        fr.h * 0.5,
                        theme::WELL,
                        1.0,
                        if typing { ACCENT } else { theme::BORDER },
                    );
                    let words = &self.find.tag_words;
                    let shown = if words.is_empty() { "new tag" } else { words.as_str() };
                    let ink = if words.is_empty() { theme::FAINT } else { TEXT };
                    let tw = p.text_in(fr.x + 18.0, fr.y + 30.0, fr.w - 36.0, Style { colour: ink, ..TITLE }, shown);
                    if typing {
                        let cx = if words.is_empty() { fr.x + 18.0 } else { fr.x + 18.0 + tw };
                        p.rect(cx + 1.0, fr.y + 16.0, 1.5, 17.0, 0.0, ACCENT);
                    }
                    hit(s, fr, Target::Prepare(Prep::Find(Bx::TagField)));
                }
                let ar = f.place(aw);
                if inside(view, ar) {
                    pill(p, s, ar, "ADD TAG", false, Bx::AddTag);
                }
            }
        }
        let most = (f.foot() - top - view.h).max(0.0);
        if let Some(open) = &mut self.find.sheet {
            open.scroll = open.scroll.min(most);
        }
        let changes = self.find.marks.changes(&sh.paths, &sh.edit);
        let fy = r.y + r.h - foot;
        p.rect(r.x, fy, r.w, 1.0, 0.0, theme::SEPARATOR);
        let preview = if sh.edit.is_empty() {
            format!("Nothing changed yet for {} songs", sh.paths.len())
        } else {
            format!("Changes {changes} of {} songs", sh.paths.len())
        };
        p.text_in(r.x + 20.0, fy + 20.0, r.w - 40.0, LINE, &preview);
        let aw = pill_w(p, "APPLY") + 40.0;
        let ar = Rect::new(r.x + r.w - aw - 16.0, fy + 24.0 + GAP * 0.5, aw, TOUCH);
        strong(p, s, ar, "APPLY", changes > 0, if changes > 0 { Bx::Apply } else { Bx::Sheet });
    }
}

/// The tags the sheet offers: every tag in use, then the ones it adds that are new.
fn sheet_tags(marks: &Marks, sh: Option<&Sheet>) -> Vec<Box<str>> {
    let mut v = marks.tags();
    for t in sh.map(|x| x.edit.add.as_slice()).unwrap_or_default() {
        if !v.contains(t) {
            v.push(t.clone());
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::super::made_map;
    use super::*;
    use crate::library;
    use crate::prepare::map;
    use crate::state::View;

    fn state(n: usize, w: f32, h: f32) -> (State, Painter) {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.entries.clear();
        for i in 0..n {
            let path = std::path::PathBuf::from(format!("/nowhere/find{i}.mp3"));
            map::put(&path, made_map(i));
            let folder = if i % 2 == 0 { "Music" } else { "Downloads" };
            s.entries.push(library::file(path, &format!("Track {i}"), &format!("Artist {}", i % 9), folder));
        }
        s.view = View::Prepare;
        s.prepare_press(Prep::Section(super::super::SONGS));
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
        frame(&mut s, &mut p, w, h);
        frame(&mut s, &mut p, w, h);
        (s, p)
    }

    fn frame(s: &mut State, p: &mut Painter, w: f32, h: f32) {
        p.begin(1.0);
        crate::sugar::paint(p, s, w, h);
    }

    fn spot(s: &State, b: Bx) -> (f32, f32) {
        let r = (s.hits.iter().rev())
            .find(|h| h.target == Target::Prepare(Prep::Find(b)))
            .unwrap_or_else(|| panic!("{b:?} laid out"))
            .rect;
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    fn tap(s: &mut State, p: &mut Painter, b: Bx, (w, h): (f32, f32)) {
        let (x, y) = spot(s, b);
        s.pointer_down(7, x + 3.0, y - 2.0);
        s.pointer_up(7, y - 2.0);
        frame(s, p, w, h);
    }

    fn swipe(s: &mut State, p: &mut Painter, b: Bx, by: f32, (w, h): (f32, f32)) {
        let (x, y) = spot(s, b);
        s.pointer_down(8, x, y);
        for k in 1..=8 {
            s.pointer_move(8, x + by * k as f32 / 8.0, y + 1.0);
            frame(s, p, w, h);
        }
        s.pointer_up(8, y + 1.0);
        frame(s, p, w, h);
    }

    /// The filter chips shown, where they fold behind FILTERS.
    fn unfold(s: &mut State, p: &mut Painter, size: (f32, f32)) {
        let shown = |s: &State, b: Bx| s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Find(b)));
        if !shown(s, Bx::Chip(Chip::Bpm)) {
            tap(s, p, Bx::Filters, size);
        }
    }

    fn row(s: &State, k: usize) -> Bx {
        Bx::Row(s.prepare.rows[k])
    }

    #[test]
    fn the_box_searches_its_own_words_and_the_chips_filter_and_sort() {
        let size = (1366.0, 768.0);
        let (mut s, mut p) = state(24, size.0, size.1);
        s.query = "Track 3".into();
        frame(&mut s, &mut p, size.0, size.1);
        assert_eq!(s.prepare.rows.len(), 24, "the library's own search leaves Prepare alone");
        tap(&mut s, &mut p, Bx::Field, size);
        assert!(s.typing(), "the box takes the keys");
        s.type_text("track 1");
        frame(&mut s, &mut p, size.0, size.1);
        let titles = |s: &State| s.prepare.rows.iter().map(|&i| s.entries[i].title.to_string()).collect::<Vec<_>>();
        assert!(titles(&s).iter().all(|t| t.contains('1')), "{:?}", titles(&s));
        assert_eq!(titles(&s).len(), 12, "every word typed is in each title");
        tap(&mut s, &mut p, Bx::Wipe, size);
        assert_eq!(s.prepare.rows.len(), 24);
        s.type_text("bpm:122-128");
        frame(&mut s, &mut p, size.0, size.1);
        assert_eq!(s.prepare.rows.len(), 12, "a query typed in the box");
        tap(&mut s, &mut p, Bx::Wipe, size);
        unfold(&mut s, &mut p, size);
        tap(&mut s, &mut p, Bx::Chip(Chip::Source), size);
        tap(&mut s, &mut p, Bx::Choice(Chip::Source, 2), size);
        assert_eq!(s.prepare.rows.len(), 12, "only the songs of the chosen folder");
        tap(&mut s, &mut p, Bx::Chip(Chip::Sort), size);
        tap(&mut s, &mut p, Bx::Choice(Chip::Sort, 3), size);
        let bpm = |s: &State, k: usize| made_map(s.prepare.rows[k] % 24).bpm;
        assert!((1..s.prepare.rows.len()).all(|k| bpm(&s, k - 1) <= bpm(&s, k)), "slowest first");
        tap(&mut s, &mut p, Bx::Clear, size);
        assert_eq!(s.prepare.rows.len(), 24);
        tap(&mut s, &mut p, Bx::Field, size);
        s.type_text("bpm:");
        frame(&mut s, &mut p, size.0, size.1);
        assert!(s.prepare.find.error.is_some(), "a query half typed is said, the words matched plainly");
    }

    #[test]
    fn swipes_shortlist_and_tag_and_every_change_undoes() {
        let size = (1024.0, 768.0);
        let (mut s, mut p) = state(12, size.0, size.1);
        let first = row(&s, 0);
        swipe(&mut s, &mut p, first, 160.0, size);
        let path = |s: &State, b: Bx| match b {
            Bx::Row(i) => s.entries[i].path().unwrap().to_string_lossy().into_owned(),
            _ => unreachable!(),
        };
        assert_eq!(s.prepare.find.marks.shortlist(), vec![path(&s, first)], "right puts it on the shortlist");
        assert!(s.prepare.picked.is_none(), "a swipe opens nothing");
        assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Find(Bx::Tray(0)))), "the tray shows it");
        let at = row(&s, 1);
        swipe(&mut s, &mut p, at, -40.0, size);
        assert!(s.prepare.find.sheet.is_none(), "a short swipe springs back");
        let at = row(&s, 1);
        swipe(&mut s, &mut p, at, -160.0, size);
        assert!(s.prepare.find.sheet.as_ref().is_some_and(|x| x.quick), "left opens the tag sheet");
        tap(&mut s, &mut p, Bx::TagField, size);
        s.type_text("Late night");
        tap(&mut s, &mut p, Bx::AddTag, size);
        tap(&mut s, &mut p, Bx::Apply, size);
        let tagged = path(&s, row(&s, 1));
        let tags = |s: &State| s.prepare.find.marks.get(&tagged).map(|m| m.tags.clone()).unwrap_or_default();
        assert_eq!(tags(&s), vec!["late-night".into()]);
        unfold(&mut s, &mut p, size);
        tap(&mut s, &mut p, Bx::Chip(Chip::Tag), size);
        tap(&mut s, &mut p, Bx::Choice(Chip::Tag, 1), size);
        assert_eq!(s.prepare.rows.len(), 1, "the tag chip finds it");
        tap(&mut s, &mut p, Bx::Undo, size);
        assert!(tags(&s).is_empty(), "the snackbar's undo takes the tag back");
        s.key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert!(s.prepare.find.marks.shortlist().is_empty(), "Ctrl+Z goes on back through the history");
        s.key(Key::Char('y'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(s.prepare.find.marks.shortlist().len(), 1);
    }

    #[test]
    fn a_held_row_chooses_and_the_sheet_edits_all_with_mixed_values() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = state(10, size.0, size.1);
        let (x, y) = spot(&s, row(&s, 0));
        s.pointer_down(4, x, y);
        crate::clock::pass(Duration::from_millis(crate::state::LONG_PRESS_MS as u64 + 100));
        s.tick();
        s.pointer_up(4, y);
        frame(&mut s, &mut p, size.0, size.1);
        assert!(s.prepare.find.selecting && s.prepare.find.chosen.len() == 1, "held, the row is chosen");
        assert!(s.prepare.picked.is_none(), "and not opened");
        let at = row(&s, 1);
        tap(&mut s, &mut p, at, size);
        let at = row(&s, 2);
        tap(&mut s, &mut p, at, size);
        let at = row(&s, 2);
        tap(&mut s, &mut p, at, size);
        assert_eq!(s.prepare.find.chosen.len(), 2, "taps choose and let go");
        tap(&mut s, &mut p, Bx::Edit, size);
        tap(&mut s, &mut p, Bx::Energy(8), size);
        tap(&mut s, &mut p, Bx::Apply, size);
        tap(&mut s, &mut p, Bx::All, size);
        tap(&mut s, &mut p, Bx::Edit, size);
        let sh = s.prepare.find.sheet.clone().expect("the sheet");
        assert_eq!(s.prepare.find.marks.summary(&sh.paths).energy, Across::Mixed, "two of ten at 8: mixed");
        tap(&mut s, &mut p, Bx::Energy(8), size);
        let sh = s.prepare.find.sheet.clone().unwrap();
        assert_eq!(s.prepare.find.marks.changes(&sh.paths, &sh.edit), 8, "the preview counts the songs it changes");
        tap(&mut s, &mut p, Bx::Apply, size);
        assert_eq!(s.prepare.find.marks.summary(&sh.paths).energy, Across::Same(Some(8)));
        tap(&mut s, &mut p, Bx::Undo, size);
        let eight =
            sh.paths.iter().filter(|x| s.prepare.find.marks.get(x).is_some_and(|m| m.energy == Some(8))).count();
        assert_eq!(eight, 2, "undone, the two of the first edit remain");
        tap(&mut s, &mut p, Bx::Done, size);
        assert!(!s.prepare.find.selecting);
    }

    #[test]
    fn the_tray_goes_with_every_section_and_its_songs_go_into_the_set() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = state(10, size.0, size.1);
        for k in [0, 1, 2] {
            let at = row(&s, k);
            swipe(&mut s, &mut p, at, 200.0, size);
        }
        s.prepare_press(Prep::Section(super::super::SETS));
        frame(&mut s, &mut p, size.0, size.1);
        assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Find(Bx::TraySet))));
        tap(&mut s, &mut p, Bx::TraySet, size);
        assert_eq!(s.prepare.set().map(|x| x.songs.len()), Some(3), "the shortlist went into a new set");
        let (x, y) = spot(&s, Bx::Tray(1));
        let to = s.prepare.areas[1];
        s.pointer_down(5, x, y);
        for k in 1..=10 {
            let f = k as f32 / 10.0;
            s.pointer_move(5, x + (to.x + 40.0 - x) * f, y + (to.y + 30.0 - y) * f);
            frame(&mut s, &mut p, size.0, size.1);
        }
        s.pointer_up(5, to.y + 30.0);
        frame(&mut s, &mut p, size.0, size.1);
        assert_eq!(s.prepare.set().map(|x| x.songs.len()), Some(4), "a tray song dragged onto the journey");
        tap(&mut s, &mut p, Bx::TrayOpen, size);
        tap(&mut s, &mut p, Bx::TrayChoose, size);
        assert_eq!((s.prepare.section, s.prepare.find.chosen.len()), (SONGS, 3));
    }

    #[test]
    fn every_control_is_big_enough_to_touch_at_every_shape() {
        let shapes = [(1920.0, 1080.0), (1366.0, 768.0), (2316.0 / 2.6, 1080.0 / 2.6)];
        for size in shapes {
            let (mut s, mut p) = state(30, size.0, size.1);
            let at = row(&s, 0);
            swipe(&mut s, &mut p, at, 200.0, size);
            unfold(&mut s, &mut p, size);
            tap(&mut s, &mut p, Bx::Chip(Chip::Key), size);
            tap(&mut s, &mut p, Bx::All, size);
            for b in [Bx::Edit, Bx::Choice(Chip::Key, 5), Bx::Tray(0), Bx::TraySet, Bx::Done] {
                spot(&s, b);
            }
            // A desk's column heads and stars are for a mouse, as the sets' buttons there are.
            let mouse =
                |t: Target| size.0 >= WIDE && matches!(t, Target::Prepare(Prep::Find(Bx::Sort(_) | Bx::Star(..))));
            let small: Vec<_> = (s.hits.iter())
                .filter(|h| {
                    matches!(h.target, Target::Prepare(Prep::Find(_)))
                        && !mouse(h.target)
                        && (h.rect.h < TOUCH || h.rect.w < TOUCH)
                })
                .map(|h| h.target)
                .collect();
            assert!(small.is_empty(), "{size:?}: {small:?}");
            tap(&mut s, &mut p, Bx::Edit, size);
            for b in [Bx::Energy(0), Bx::Cancel] {
                spot(&s, b);
            }
            assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Find(Bx::Sheet))), "{size:?} sheet");
        }
    }

    #[test]
    fn a_column_head_sorts_and_turns_round_and_stars_come_by_a_press_or_a_key() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = state(12, size.0, size.1);
        let tempos = |s: &State| -> Vec<f32> {
            s.prepare.rows.iter().map(|&r| map::get(s.entries[r].path().unwrap()).unwrap().bpm).collect()
        };
        tap(&mut s, &mut p, Bx::Sort(3), size);
        assert!(tempos(&s).windows(2).all(|w| w[0] <= w[1]), "slowest first");
        tap(&mut s, &mut p, Bx::Sort(3), size);
        assert!(tempos(&s).windows(2).all(|w| w[0] >= w[1]), "pressed again, fastest first");
        let row = s.prepare.rows[0];
        let path = Prepare::path_of(&s, row).unwrap();
        let stars = |s: &State| s.prepare.find.marks.get(&path).and_then(|m| m.rating);
        tap(&mut s, &mut p, Bx::Star(row, 4), size);
        assert_eq!(stars(&s), Some(4));
        tap(&mut s, &mut p, Bx::Star(row, 4), size);
        assert_eq!(stars(&s), None, "the same star again takes them off");
        s.prepare_press(Prep::Row(row));
        assert!(s.prepare_key(Key::Char('5'), Mods::default()));
        assert_eq!(stars(&s), Some(5));
        tap(&mut s, &mut p, Bx::Chip(Chip::Rating), size);
        tap(&mut s, &mut p, Bx::Choice(Chip::Rating, 4), size);
        assert_eq!(s.prepare.rows, vec![row], "only the five-star song is left");
        assert!(s.prepare_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() }));
        assert_eq!(stars(&s), None, "a star given by a key is undone");
    }

    #[test]
    fn page_keys_move_the_cursor_and_the_list_follows_it() {
        let size = (1366.0, 768.0);
        let (mut s, mut p) = state(60, size.0, size.1);
        s.prepare_press(Prep::Row(s.prepare.rows[0]));
        s.prepare_key(Key::End, Mods::default());
        frame(&mut s, &mut p, size.0, size.1);
        assert_eq!(s.prepare.cursor, 59);
        let last = s.prepare.rows[59];
        assert!(s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Find(Bx::Row(last)))), "the last row is shown");
        s.prepare_key(Key::PageUp, Mods::default());
        assert!(s.prepare.cursor < 59 && s.prepare.cursor > 40, "{}", s.prepare.cursor);
        s.prepare_key(Key::Home, Mods::default());
        assert_eq!(s.prepare.cursor, 0);
    }

    #[test]
    fn every_play_button_is_a_finger_wide_on_a_lying_phone_and_filters_fold_there() {
        let size = (2316.0 / 2.6, 1080.0 / 2.6);
        let (mut s, mut p) = state(12, size.0, size.1);
        frame(&mut s, &mut p, size.0, size.1);
        let small: Vec<_> = (s.hits.iter())
            .filter(|h| matches!(h.target, Target::Prepare(Prep::Find(Bx::Hear(_) | Bx::Filters))))
            .filter(|h| h.rect.w < 44.0 || h.rect.h < 44.0)
            .map(|h| h.target)
            .collect();
        assert!(small.is_empty(), "{small:?}");
        let shown = |s: &State, b: Bx| s.hits.iter().any(|h| h.target == Target::Prepare(Prep::Find(b)));
        assert!(shown(&s, Bx::Hear(s.prepare.rows[0])) && !shown(&s, Bx::Chip(Chip::Bpm)));
        assert!(
            !s.hits.iter().any(|h| matches!(h.target, Target::Prepare(Prep::Find(Bx::Star(..))))),
            "stars by the sheet"
        );
    }

    /// A library with plays, stars, tags, a shortlist and one song ready, as a DJ's has after a while.
    #[test]
    fn a_smart_list_puts_its_search_in_the_box_and_a_search_is_kept_as_one() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = state(24, size.0, size.1);
        let n = s.prepare.rows.len();
        tap(&mut s, &mut p, Bx::View(0), size);
        assert_eq!(s.prepare.find.words, "status:unmapped");
        assert!(s.prepare.rows.is_empty(), "every song here is mapped");
        tap(&mut s, &mut p, Bx::View(0), size);
        assert_eq!((s.prepare.find.words.as_str(), s.prepare.rows.len()), ("", n), "pressed again, it goes");
        s.prepare.find.words = "Track 1".into();
        s.prepare.find.rev += 1;
        frame(&mut s, &mut p, size.0, size.1);
        tap(&mut s, &mut p, Bx::SaveView, size);
        let views = s.prepare.find.views.as_ref().unwrap();
        assert!(views.list.iter().any(|v| v.query == "Track 1" && v.pinned), "kept and pinned");
        tap(&mut s, &mut p, Bx::SaveView, size);
        assert!(!s.prepare.find.views.as_ref().unwrap().list.iter().any(|v| v.query == "Track 1"), "forgotten");
    }

    #[test]
    fn chosen_songs_go_to_the_set_and_are_made_ready_then_unready_together() {
        let size = (1366.0, 768.0);
        let (mut s, mut p) = state(12, size.0, size.1);
        tap(&mut s, &mut p, Bx::All, size);
        tap(&mut s, &mut p, Bx::Nothing, size);
        assert!(s.prepare.find.chosen.is_empty(), "none chosen");
        for k in 0..3 {
            let r = s.prepare.rows[k];
            tap(&mut s, &mut p, Bx::Row(r), size);
        }
        assert_eq!(s.prepare.find.chosen.len(), 3);
        tap(&mut s, &mut p, Bx::AddChosen, size);
        assert_eq!(s.prepare.set().map(|x| x.songs.len()), Some(3), "three in the set");
        tap(&mut s, &mut p, Bx::ReadyChosen, size);
        let ready = |s: &State| {
            s.prepare.find.chosen.iter().filter(|p| s.prepare.find.marks.get(p).is_some_and(|m| m.ready)).count()
        };
        assert_eq!(ready(&s), 3);
        tap(&mut s, &mut p, Bx::ReadyChosen, size);
        assert_eq!(ready(&s), 0, "all were ready: now none");
    }

    fn lived_in(s: &mut State) {
        for (k, stars) in [(0, 5), (1, 4), (3, 3), (5, 5), (8, 2)] {
            let row = s.prepare.rows[k];
            tap_free(s, Bx::Star(row, stars));
        }
        let paths: Vec<String> = (0..4).filter_map(|k| Prepare::path_of(s, s.prepare.rows[k])).collect();
        let warm = Edit { add: vec!["warm".into(), "vocal".into()], ready: Some(true), ..Edit::default() };
        s.prepare.find.marks.apply(&paths[..2], &warm, "t");
        s.prepare.find.marks.hold(&paths[2..], "t");
        for k in [0, 2, 2, 5, 0, 0] {
            let e = s.entries[k].clone();
            let play = crate::plays::Play {
                at: 1_000 + k as u64,
                decks: true,
                key: crate::state::entry_key(&e),
                title: e.title.to_string(),
                artist: e.artist.to_string(),
            };
            s.plays.add(play);
        }
    }

    fn tap_free(s: &mut State, b: Bx) {
        s.prepare_press(Prep::Find(b));
    }

    /// Every Prepare screen of this lane at a desk's, a laptop's and two lying phones' sizes, written to
    /// /tmp/prep/ as rv-<shape>-<screen>; PREP_SHAPE=<name> draws only that shape.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures_of_home_songs_track_and_inbox() {
        use super::super::inbox::Ib;
        use super::super::track::Tk;
        use crate::prepare::inbox::ISSUES;
        std::fs::create_dir_all("/tmp/prep").unwrap();
        let shapes = [
            ("desk", 1920.0, 1080.0, 1.0),
            ("laptop", 1366.0, 768.0, 1.0),
            ("side", 2316.0, 1080.0, 2.6),
            ("small", 1600.0, 720.0, 2.0),
        ];
        let only = std::env::var("PREP_SHAPE").ok();
        for (name, w, h, scale) in shapes {
            if only.as_deref().is_some_and(|o| o != name) {
                continue;
            }
            let size = (w / scale, h / scale);
            let shot = |s: &mut State, p: &mut Painter, what: &str| {
                super::super::tests::shoot(s, p, (w, h, scale), &format!("rv-{name}-{what}"));
            };
            let press = |s: &mut State, p: &mut Painter, t: Prep| {
                s.prepare_press(t);
                crate::clock::pass(Duration::from_millis(600));
                frame(s, p, size.0, size.1);
            };
            let (mut s, mut p) = state(40, size.0, size.1);
            let row = s.prepare.rows[2];
            press(&mut s, &mut p, Prep::Row(row));
            lived_in(&mut s);
            crate::clock::pass(SAID);
            press(&mut s, &mut p, Prep::Home);
            crate::clock::pass(Duration::from_millis(1500));
            frame(&mut s, &mut p, size.0, size.1);
            shot(&mut s, &mut p, "home");
            press(&mut s, &mut p, Prep::Section(SONGS));
            s.prepare.sheet = false;
            frame(&mut s, &mut p, size.0, size.1);
            shot(&mut s, &mut p, "songs");
            press(&mut s, &mut p, Prep::Row(row));
            shot(&mut s, &mut p, "songs-picked");
            s.prepare.sheet = false;
            frame(&mut s, &mut p, size.0, size.1);
            unfold(&mut s, &mut p, size);
            shot(&mut s, &mut p, "songs-filters");
            tap(&mut s, &mut p, Bx::Chip(Chip::Rating), size);
            shot(&mut s, &mut p, "songs-chip");
            tap(&mut s, &mut p, Bx::Chip(Chip::Rating), size);
            tap(&mut s, &mut p, Bx::All, size);
            for k in [1, 3, 4] {
                let r = s.prepare.rows[k];
                tap_free(&mut s, Bx::Row(r));
            }
            frame(&mut s, &mut p, size.0, size.1);
            shot(&mut s, &mut p, "songs-multi");
            tap(&mut s, &mut p, Bx::Edit, size);
            shot(&mut s, &mut p, "songs-edit");
            tap(&mut s, &mut p, Bx::Cancel, size);
            press(&mut s, &mut p, Prep::Home);
            press(&mut s, &mut p, Prep::EditTrack);
            shot(&mut s, &mut p, "track");
            for k in 0..4u8 {
                s.prepare.track.cursor = 12.0 + f64::from(k) * 31.0;
                press(&mut s, &mut p, Prep::Track(Tk::Pad(k)));
            }
            press(&mut s, &mut p, Prep::Track(Tk::Loop(8)));
            shot(&mut s, &mut p, "track-pad");
            press(&mut s, &mut p, Prep::Track(Tk::Zoom(1)));
            press(&mut s, &mut p, Prep::Track(Tk::Zoom(1)));
            shot(&mut s, &mut p, "track-zoom");
            press(&mut s, &mut p, Prep::Track(Tk::Close));
            s.entries.push(library::file("/nowhere/inbox-new.mp3".into(), "New one", "Someone", "Music"));
            press(&mut s, &mut p, Prep::Section(super::super::INBOX));
            shot(&mut s, &mut p, "inbox");
            for k in 0..ISSUES.len() as u8 {
                press(&mut s, &mut p, Prep::Inbox(Ib::Card(k)));
                shot(&mut s, &mut p, &format!("inbox-group{k}"));
                press(&mut s, &mut p, Prep::Inbox(Ib::Back));
            }
            press(&mut s, &mut p, Prep::Inbox(Ib::FixNext));
            shot(&mut s, &mut p, "inbox-fix");
            press(&mut s, &mut p, Prep::Inbox(Ib::Close));
            press(&mut s, &mut p, Prep::Inbox(Ib::AutoFix));
            shot(&mut s, &mut p, "inbox-autofix");
            press(&mut s, &mut p, Prep::Inbox(Ib::Close));
            press(&mut s, &mut p, Prep::Inbox(Ib::Jobs));
            shot(&mut s, &mut p, "inbox-jobs");
        }
    }
}
