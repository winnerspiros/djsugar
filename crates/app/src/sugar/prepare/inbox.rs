//! Prepare's Inbox: library songs grouped by what they still need, "Fix next" walking them one at a time with
//! the right tool open, "Auto-fix all" for what needs no ear, and the jobs sheet saying what runs, why it is
//! held and how long the rest will take, with "map now" past the holds.

use std::path::{Path, PathBuf};

use super::{ACCENT, DIM, Prep, Prepare, TEXT, chip, empty, fade, hit};
use crate::prepare::inbox::{self as model, Fine, ISSUES, Issue, Need};
use crate::prepare::map::{self as maps, Push, Rule};
use crate::state::{State, Target, View};
use crate::theme;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

/// The touch size of every control here.
const GOOD: f32 = 48.0;
const TITLE: Style = Style::new(16.0, Weight::Semibold, TEXT);
const LINE: Style = Style::new(12.0, Weight::Regular, TEXT);
const NOTE: Style = Style::new(11.0, Weight::Regular, DIM);
const CAP: Style = Style::new(10.0, Weight::Bold, DIM);
const COUNT: Style = Style::new(22.0, Weight::Bold, TEXT);
const WARN: u32 = rgb(0xffb74d);

/// Auto-fix's presets: a name and the issues it fixes.
const PRESETS: [(&str, &[Issue]); 2] = [
    ("INTAKE", &[Issue::Unmapped, Issue::NoCues, Issue::NoLyrics]),
    ("MAPS AND CUES", &[Issue::Unmapped, Issue::NoCues]),
];

/// What a press in the Inbox or the jobs sheet touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ib {
    /// An issue's card, by its place in [`ISSUES`].
    Card(u8),
    Back,
    /// A song of the open group, by its place in the library: Fix next from it.
    Row(usize),
    FixNext,
    AutoFix,
    Preset(u8),
    Go,
    Close,
    /// One of the open song's tools, by its place in [`tools`].
    Tool(u8),
    Fine,
    Skip,
    /// A sheet's ground, so a press there does not fall through.
    Sheet,
    Jobs,
    MapWaiting,
    MapSet,
    MapAll,
    Warm,
    Calm,
}

/// What Fix next may do for a song.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tool {
    MapNow,
    LookAgain,
    ConfirmGrid,
    OnDeck,
    PutCues,
    CatalogueKey,
    LookWords,
}

impl Tool {
    fn label(self) -> &'static str {
        match self {
            Tool::MapNow => "MAP NOW",
            Tool::LookAgain => "LOOK FOR THE FILE AGAIN",
            Tool::ConfirmGrid => "CONFIRM GRID",
            Tool::OnDeck => "CHECK ON A DECK",
            Tool::PutCues => "PUT CUES ON THE PARTS",
            Tool::CatalogueKey => "USE THE CATALOGUE'S KEY",
            Tool::LookWords => "LOOK FOR WORDS ONLINE",
        }
    }
}

/// The Inbox's own state, one field of [`Prepare`].
#[derive(Debug, Default)]
pub struct Inbox {
    needs: Vec<Need>,
    counts: [usize; ISSUES.len()],
    at: (usize, usize, u64, u64, u64, usize),
    counted: Option<std::time::Instant>,
    asked: usize,
    fine: Option<Fine>,
    open: Option<Issue>,
    /// Fix next: the issue walked and the song at it, by its place in the library.
    walk: Option<(Issue, usize)>,
    preset: Option<u8>,
    pub(super) jobs: bool,
    scroll: f32,
    area: Rect,
}

fn t(b: Ib) -> Prep {
    Prep::Inbox(b)
}

fn path_of(s: &State, row: usize) -> Option<PathBuf> {
    s.entries.get(row)?.path().map(Path::to_path_buf)
}

/// A deck not playing, for a song to be checked on.
fn free_deck(s: &State) -> usize {
    (0..s.telemetry.decks.len()).find(|&d| !s.telemetry.decks[d].playing).unwrap_or(0)
}

/// What can be done for a song with this issue, and whether its map is there.
fn tools(i: Issue, mapped: bool, key_differs: bool) -> Vec<Tool> {
    match i {
        Issue::Unmapped => vec![Tool::MapNow],
        Issue::Grid => vec![Tool::ConfirmGrid, Tool::OnDeck],
        Issue::NoCues if mapped => vec![Tool::PutCues, Tool::OnDeck],
        Issue::NoCues => vec![Tool::MapNow, Tool::OnDeck],
        Issue::Conflict if key_differs => vec![Tool::CatalogueKey, Tool::OnDeck],
        Issue::Conflict | Issue::Duplicate => vec![Tool::OnDeck],
        Issue::NoLyrics => vec![Tool::LookWords],
        Issue::Missing => vec![Tool::LookAgain],
        Issue::Untagged => Vec::new(),
    }
}

/// Words for a span of time, to the nearest minute once past one.
fn time_words(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min", s.div_ceil(60))
    } else {
        format!("{} h {} min", s / 3600, (s % 3600) / 60)
    }
}

/// The song-map pass in a line: what it does, or why it waits, and how long the rest will take.
pub fn maps_line(st: &maps::Status) -> String {
    let n = st.waiting + usize::from(st.doing.is_some());
    if n == 0 {
        return "Song maps: all made".into();
    }
    let eta = st.eta().map(|d| format!(", about {} left", time_words(d))).unwrap_or_default();
    match st.rule {
        Some(Rule::Stop(why)) => format!("Song maps: {n} waiting, held: {why}"),
        Some(Rule::Small(why)) if st.push == Push::None => format!("Song maps: {n} waiting, one a minute: {why}{eta}"),
        Some(Rule::Small(_)) => format!("Song maps: {n} waiting, on the little cores{eta}"),
        Some(Rule::Free) => format!("Song maps: {n} waiting, mapping{eta}"),
        None => format!("Song maps: {n} waiting"),
    }
}

/// The short form, for the chip in the head.
fn maps_short(st: &maps::Status) -> String {
    let n = st.waiting + usize::from(st.doing.is_some());
    match st.rule {
        _ if n == 0 => "JOBS".into(),
        Some(Rule::Stop(_)) => format!("MAPS {n} HELD"),
        _ => format!("MAPS {n}"),
    }
}

impl Prepare {
    /// Counts the Inbox again when what it rests on changed, at most twice a second while facts pour in.
    fn inbox_refresh(&mut self, s: &State) {
        let ib = &mut self.inbox;
        if ib.asked != s.entries.len() {
            ib.asked = s.entries.len();
            model::ask(s.entries.iter().filter_map(|e| e.path()));
        }
        let fine = ib.fine.get_or_insert_with(|| if cfg!(test) { Fine::default() } else { Fine::load() });
        let at = (
            s.entries.len(),
            maps::progress().0,
            model::rev(),
            s.store.rev,
            fine.rev,
            crate::flow::perceive::known(s).count(),
        );
        let due = ib.counted.is_none_or(|c| crate::clock::elapsed(c).as_millis() >= 500);
        if at == ib.at || (!due && at.4 == ib.at.4 && at.3 == ib.at.3) {
            return;
        }
        ib.at = at;
        ib.counted = Some(crate::clock::now());
        ib.needs = model::needs(s, fine);
        ib.counts = std::array::from_fn(|k| ib.needs.iter().filter(|n| n.has(ISSUES[k])).count());
    }

    #[cfg(test)]
    pub(super) fn inbox_counts(&self) -> [usize; ISSUES.len()] {
        self.inbox.counts
    }

    #[cfg(test)]
    pub(super) fn walking(&self) -> Option<(Issue, usize)> {
        self.inbox.walk
    }

    /// Songs with anything to do, and those not mapped: the home's count.
    pub(super) fn inbox_summary(&mut self, s: &State) -> (usize, usize) {
        self.inbox_refresh(s);
        (self.inbox.needs.len(), self.count(Issue::Unmapped))
    }

    fn count(&self, i: Issue) -> usize {
        self.inbox.counts[ISSUES.iter().position(|&x| x == i).unwrap_or(0)]
    }

    /// The song after `row` with issue `i`, else the first song of the next issue with any.
    fn next_need(&self, i: Issue, row: Option<usize>) -> Option<(Issue, usize)> {
        let after = |i: Issue, from: Option<usize>| {
            self.inbox.needs.iter().find(|n| n.has(i) && from.is_none_or(|r| n.row > r)).map(|n| (i, n.row))
        };
        if let Some(x) = after(i, row) {
            return Some(x);
        }
        let k = ISSUES.iter().position(|&x| x == i).unwrap_or(0);
        ISSUES[k + 1..].iter().find_map(|&j| after(j, None))
    }

    fn walk_on(&mut self, s: &mut State) {
        let Some((i, row)) = self.inbox.walk else { return };
        self.inbox_refresh_now(s);
        self.inbox.walk = self.next_need(i, Some(row));
        if self.inbox.walk.is_none() {
            s.toast = Some(("Nothing more to fix: the Inbox is clear".into(), crate::clock::now()));
        }
    }

    fn inbox_refresh_now(&mut self, s: &State) {
        self.inbox.at = Default::default();
        self.inbox.counted = None;
        self.inbox_refresh(s);
    }

    fn mark_fine(&mut self, s: &State, i: Issue, row: usize) {
        if let (Some(p), Some(f)) = (path_of(s, row), self.inbox.fine.as_mut()) {
            f.mark(&p.to_string_lossy(), i);
        }
    }

    pub(super) fn inbox_press(&mut self, s: &mut State, b: Ib) {
        self.inbox_refresh(s);
        match b {
            Ib::Card(k) => {
                self.inbox.open = ISSUES.get(usize::from(k)).copied();
                self.inbox.scroll = 0.0;
            }
            Ib::Back => self.inbox.open = None,
            Ib::Row(row) => self.inbox.walk = self.inbox.open.map(|i| (i, row)),
            Ib::FixNext => {
                // The open group first, else the first song of the first issue with any.
                let open = self.inbox.open.and_then(|i| self.next_need(i, None).filter(|x| x.0 == i));
                let any =
                    || ISSUES.iter().find_map(|&i| self.inbox.needs.iter().find(|n| n.has(i)).map(|n| (i, n.row)));
                self.inbox.walk = open.or_else(any);
                if self.inbox.walk.is_none() {
                    s.toast = Some(("Nothing to fix".into(), crate::clock::now()));
                }
            }
            Ib::AutoFix => self.inbox.preset = Some(0),
            Ib::Preset(n) => self.inbox.preset = Some(n),
            Ib::Go => {
                if let Some(n) = self.inbox.preset.take() {
                    self.auto_fix(s, PRESETS[usize::from(n) % PRESETS.len()].1);
                }
            }
            Ib::Close => {
                self.inbox.walk = None;
                self.inbox.preset = None;
                self.inbox.jobs = false;
            }
            Ib::Tool(n) => self.use_tool(s, n),
            Ib::Fine => {
                if let Some((i, row)) = self.inbox.walk {
                    self.mark_fine(s, i, row);
                    self.walk_on(s);
                }
            }
            Ib::Skip => self.walk_on(s),
            Ib::Sheet => {}
            Ib::Jobs => self.inbox.jobs = !self.inbox.jobs,
            Ib::MapWaiting => {
                let unmapped: Vec<PathBuf> = s
                    .entries
                    .iter()
                    .filter_map(|e| e.path())
                    .filter(|p| maps::get(p).is_none())
                    .map(Path::to_path_buf)
                    .collect();
                maps::now(&unmapped, Push::Now);
                let say = format!("{} songs mapped now, before anything else", unmapped.len());
                s.toast = Some((say, crate::clock::now()));
            }
            Ib::MapSet => {
                let songs: Vec<PathBuf> =
                    self.set().map(|x| x.songs.iter().map(|x| PathBuf::from(&x.path)).collect()).unwrap_or_default();
                maps::now(&songs, Push::Now);
                s.toast = Some((format!("The set's {} songs are mapped first", songs.len()), crate::clock::now()));
            }
            Ib::MapAll => {
                let all: Vec<PathBuf> = s.entries.iter().filter_map(|e| e.path()).map(Path::to_path_buf).collect();
                maps::now(&all, Push::Now);
                s.toast = Some(("Every song not mapped is mapped now".into(), crate::clock::now()));
            }
            Ib::Warm => maps::now(&[], Push::Warm),
            Ib::Calm => maps::calm(),
        }
    }

    fn use_tool(&mut self, s: &mut State, n: u8) {
        let Some((i, row)) = self.inbox.walk else { return };
        let Some(path) = path_of(s, row) else { return };
        let m = maps::get(&path);
        let differs = self.key_differs(s, &path);
        let Some(&tool) = tools(i, m.is_some(), differs).get(usize::from(n)) else { return };
        let key = path.to_string_lossy().into_owned();
        let say = match tool {
            Tool::MapNow => {
                maps::now(std::slice::from_ref(&path), Push::Now);
                "Mapped next, before anything else".to_string()
            }
            Tool::LookAgain => {
                model::again(&path);
                "Looked for again; it leaves the Inbox once it is there".to_string()
            }
            Tool::ConfirmGrid => {
                let grid =
                    model::facts(&path).and_then(|f| f.grid).or(m.as_ref().map(|m| (f64::from(m.bpm), m.downbeat)));
                let Some(grid) = grid else { return };
                let old = s.store.get(&key).unwrap_or_default();
                s.store.put(&key, crate::store::Saved { grid: Some(grid), locked: true, ..old });
                format!("Grid kept at {:.1} BPM and locked", grid.0)
            }
            Tool::OnDeck => {
                let d = free_deck(s);
                s.load_deck(d, row);
                s.view = View::Dj;
                let say = format!("On deck {}: Prepare's Fix next waits where you left it", d + 1);
                s.toast = Some((say, crate::clock::now()));
                return;
            }
            Tool::PutCues => {
                let rate = model::facts(&path).and_then(|f| f.rate);
                let (Some(m), Some(rate)) = (m, rate) else { return };
                let Some(cues) = model::cues_of(&m, f64::from(rate)) else { return };
                let old = s.store.get(&key).unwrap_or_default();
                s.store.put(&key, crate::store::Saved { cues, ends: [None; 8], ..old });
                format!("{} cues put on its parts", cues.iter().flatten().count())
            }
            Tool::CatalogueKey => {
                let Some(k) = self.catalogue_key(s, &path) else { return };
                let tone = sugar_analysis::Key { tonic: k.tonic, minor: k.minor };
                let old = s.store.get(&key).unwrap_or_default();
                s.store.put(&key, crate::store::Saved { key: Some(tone), ..old });
                s.know_key(&key, tone);
                format!("Key kept as {}", k.wheel())
            }
            Tool::LookWords => {
                let e = &s.entries[row];
                let secs = m.as_ref().map_or(0.0, |m| m.duration);
                model::words::ask(path.clone(), &e.artist, &e.title, secs);
                "Words looked for in the background".to_string()
            }
        };
        s.toast = Some((say, crate::clock::now()));
        self.walk_on(s);
    }

    fn catalogue_key(&self, s: &State, path: &Path) -> Option<djsugar_engine::key::Key> {
        let key = path.to_string_lossy();
        let meta = crate::flow::perceive::profile(s, &key)?.meta.as_ref()?;
        djsugar_engine::key::Key::parse(&meta.key)
    }

    fn key_differs(&self, s: &State, path: &Path) -> bool {
        let heard = maps::get(path).and_then(|m| m.key);
        self.catalogue_key(s, path).zip(heard).is_some_and(|(a, b)| a != b)
    }

    /// Fixes every song with these issues that needs no ear; says what was done.
    fn auto_fix(&mut self, s: &mut State, issues: &[Issue]) {
        let (mut mapped, mut cued, mut words) = (Vec::new(), 0usize, 0usize);
        let needs = self.inbox.needs.clone();
        let mut puts = Vec::new();
        for n in needs {
            let Some(path) = path_of(s, n.row) else { continue };
            let m = maps::get(&path);
            if issues.contains(&Issue::Unmapped) && n.has(Issue::Unmapped) {
                mapped.push(path.clone());
            }
            if issues.contains(&Issue::NoCues) && n.has(Issue::NoCues) {
                let rate = model::facts(&path).and_then(|f| f.rate);
                if let Some(cues) = m.as_ref().zip(rate).and_then(|(m, r)| model::cues_of(m, f64::from(r))) {
                    let key = path.to_string_lossy().into_owned();
                    let old = s.store.get(&key).unwrap_or_default();
                    puts.push((key, crate::store::Saved { cues, ends: [None; 8], ..old }));
                    cued += 1;
                }
            }
            if issues.contains(&Issue::NoLyrics) && n.has(Issue::NoLyrics) {
                let e = &s.entries[n.row];
                model::words::ask(path, &e.artist, &e.title, m.as_ref().map_or(0.0, |m| m.duration));
                words += 1;
            }
        }
        s.store.put_all(puts);
        maps::now(&mapped, Push::Now);
        crate::log::note(&format!(
            "inbox: auto-fix asked {} maps, cued {cued}, looked for words of {words}",
            mapped.len()
        ));
        s.toast = Some((
            format!("Auto-fix: {} songs to map now, cues on {cued}, words looked for {words}", mapped.len()),
            crate::clock::now(),
        ));
        self.inbox_refresh_now(s);
    }

    pub(super) fn inbox_wheel(&mut self, dy: f32) {
        self.inbox.scroll = (self.inbox.scroll - dy).max(0.0);
    }

    /// The jobs chip in the head, `room` wide at most; returns how wide it was drawn.
    pub(super) fn jobs_chip(&mut self, p: &mut Painter, s: &mut State, x: f32, y: f32, room: f32, h: f32) -> f32 {
        let st = maps::status();
        let short = maps_short(&st);
        let w = (p.text_width(CAP, &short) + 28.0).max(GOOD).min(room);
        let b = Rect::new(x - w, y, w, h);
        let held = matches!(st.rule, Some(Rule::Stop(_))) && st.waiting > 0;
        let fill = if self.inbox.jobs {
            ACCENT
        } else if s.pressed(Target::Prepare(t(Ib::Jobs))) {
            theme::PRESSED
        } else {
            theme::RAISED
        };
        p.rect(b.x, b.y, b.w, b.h, b.h * 0.5, fill);
        if held {
            p.outlined(b.x, b.y, b.w, b.h, b.h * 0.5, 0, 1.0, WARN);
        }
        let colour = if self.inbox.jobs {
            rgb(0x151329)
        } else if held {
            WARN
        } else {
            TEXT
        };
        theme::centred(p, b, Style { colour, ..CAP }, &short);
        // The whole head's height, so a finger finds it.
        hit(s, Rect::new(b.x, y - 6.0, w, h + 12.0), Target::Prepare(t(Ib::Jobs)));
        w
    }

    /// The Inbox in `r`, under the head.
    pub(super) fn inbox_paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.inbox_refresh(s);
        let pad = if r.w < 700.0 { 12.0 } else { 16.0 };
        let r = Rect::new(r.x + pad, r.y + pad, r.w - pad * 2.0, r.h - pad);
        self.inbox.area = r;
        // The two big actions first: they are what the Inbox is for.
        let total = self.inbox.needs.len();
        let fw = ((r.w - 8.0) * 0.5).min(260.0);
        let fix = Rect::new(r.x, r.y, fw, GOOD + 4.0);
        p.rect(fix.x, fix.y, fix.w, fix.h, fix.h * 0.5, if total > 0 { ACCENT } else { theme::RAISED });
        theme::centred(p, fix, Style { colour: if total > 0 { rgb(0x151329) } else { DIM }, ..TITLE }, "Fix next");
        hit(s, fix, Target::Prepare(t(Ib::FixNext)));
        let auto = Rect::new(fix.x + fw + 8.0, r.y, fw, GOOD + 4.0);
        chip(p, s, auto, "AUTO-FIX ALL", false, t(Ib::AutoFix));
        let mut y = r.y + GOOD + 16.0;
        let say = if total == 0 { "Every song is ready.".to_string() } else { format!("{total} songs need something") };
        p.text_in(r.x, y + 4.0, r.w, NOTE, &say);
        y += 16.0;
        let body = Rect::new(r.x, y, r.w, r.y + r.h - y);
        match self.inbox.open {
            Some(i) => self.group(p, s, body, i),
            None => self.cards(p, s, body),
        }
        if self.inbox.walk.is_some() {
            self.fix_sheet(p, s, r);
        } else if self.inbox.preset.is_some() {
            self.auto_sheet(p, s, r);
        }
    }

    fn cards(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let shown: Vec<(usize, Issue)> =
            ISSUES.iter().enumerate().filter(|(k, _)| self.inbox.counts[*k] > 0).map(|(k, &i)| (k, i)).collect();
        if shown.is_empty() {
            return empty(
                p,
                r,
                "Inbox clear",
                "Every song is mapped, cued and checked. New songs show here as they come.",
            );
        }
        let cols = if r.w >= 1100.0 {
            4
        } else if r.w >= 640.0 {
            2
        } else {
            1
        };
        let gap = 10.0;
        let cw = (r.w - gap * (cols as f32 - 1.0)) / cols as f32;
        let ch = 80.0;
        let rows = shown.len().div_ceil(cols);
        let most = (rows as f32 * (ch + gap) - r.h).max(0.0);
        self.inbox.scroll = self.inbox.scroll.min(most);
        for (n, &(k, i)) in shown.iter().enumerate() {
            let x = r.x + (n % cols) as f32 * (cw + gap);
            let y = r.y + (n / cols) as f32 * (ch + gap) - self.inbox.scroll;
            if y < r.y - 0.5 || y + ch > r.y + r.h + 0.5 {
                continue;
            }
            let c = Rect::new(x, y, cw, ch);
            let fill = if s.pressed(Target::Prepare(t(Ib::Card(k as u8)))) { theme::PRESSED } else { theme::PANEL };
            p.outlined(c.x, c.y, c.w, c.h, 14.0, fill, 1.0, theme::BORDER);
            p.rect(c.x, c.y + 14.0, 4.0, c.h - 28.0, 2.0, if i.auto() { ACCENT } else { WARN });
            let count = self.inbox.counts[k].to_string();
            let nw = p.text_width(COUNT, &count);
            p.text(c.x + c.w - nw - 16.0, c.y + 34.0, COUNT, &count);
            p.text_in(c.x + 18.0, c.y + 30.0, c.w - nw - 44.0, TITLE, i.name());
            p.text_in(c.x + 18.0, c.y + 54.0, c.w - 34.0, NOTE, i.why());
            let how = if i.auto() { "AUTO-FIX CAN DO THESE" } else { "NEEDS YOUR EAR" };
            p.text_in(
                c.x + 18.0,
                c.y + 72.0,
                c.w - 34.0,
                Style { colour: if i.auto() { ACCENT } else { WARN }, ..CAP },
                how,
            );
            hit(s, c, Target::Prepare(t(Ib::Card(k as u8))));
        }
    }

    fn group(&mut self, p: &mut Painter, s: &mut State, r: Rect, i: Issue) {
        chip(p, s, Rect::new(r.x, r.y, 92.0, GOOD), "< ALL", false, t(Ib::Back));
        p.text_in(r.x + 104.0, r.y + 22.0, r.w - 104.0, TITLE, &format!("{}  {}", i.name(), self.count(i)));
        p.text_in(r.x + 104.0, r.y + 40.0, r.w - 104.0, NOTE, i.why());
        let list = Rect::new(r.x, r.y + GOOD + 10.0, r.w, r.h - GOOD - 10.0);
        let rows: Vec<usize> = self.inbox.needs.iter().filter(|n| n.has(i)).map(|n| n.row).collect();
        let rh = 60.0;
        let most = (rows.len() as f32 * rh - list.h).max(0.0);
        self.inbox.scroll = self.inbox.scroll.min(most);
        let first = (self.inbox.scroll / rh) as usize;
        for (k, &row) in rows.iter().enumerate().skip(first) {
            let y = list.y + k as f32 * rh - self.inbox.scroll;
            if y + rh > list.y + list.h + 0.5 {
                break;
            }
            let e = &s.entries[row];
            let b = Rect::new(list.x, y, list.w, rh - 4.0);
            p.rect(
                b.x,
                b.y,
                b.w,
                b.h,
                10.0,
                if s.pressed(Target::Prepare(t(Ib::Row(row)))) { theme::PRESSED } else { theme::PANEL },
            );
            let detail = self.detail(s, i, row);
            p.text_in(b.x + 14.0, b.y + 22.0, b.w - 110.0, LINE, &e.title);
            let artist = if e.artist.is_empty() { "no artist" } else { &e.artist };
            p.text_in(b.x + 14.0, b.y + 41.0, b.w - 110.0, NOTE, &format!("{artist} - {detail}"));
            theme::centred(
                p,
                Rect::new(b.x + b.w - 84.0, b.y + 4.0, 76.0, b.h - 8.0),
                Style { colour: ACCENT, ..CAP },
                "FIX",
            );
            hit(s, b, Target::Prepare(t(Ib::Row(row))));
        }
    }

    /// What is wrong with a song, in words.
    fn detail(&self, s: &State, i: Issue, row: usize) -> String {
        let Some(path) = path_of(s, row) else { return String::new() };
        let f = model::facts(&path);
        let m = maps::get(&path);
        match i {
            Issue::Missing => format!("looked for at {}", path.display()),
            Issue::Unmapped => maps_line(&maps::status()),
            Issue::Grid => match f.and_then(|f| f.grid) {
                Some((bpm, _)) => format!("{bpm:.1} BPM found, its beats not sure"),
                None => "no beats found yet: load it once or check by ear".into(),
            },
            Issue::NoCues if m.is_some() => "its map's parts can take cues".into(),
            Issue::NoCues => "map it first, then cues go on its parts".into(),
            Issue::Conflict => m
                .as_ref()
                .and_then(|m| {
                    let meta = crate::flow::perceive::profile(s, &path.to_string_lossy())?.meta.as_ref()?;
                    model::conflict(m, Some((meta.bpm, djsugar_engine::key::Key::parse(&meta.key))))
                })
                .unwrap_or_default(),
            Issue::Untagged => format!("in {}", s.entries[row].folder),
            Issue::Duplicate => format!("in {}", s.entries[row].folder),
            Issue::NoLyrics => "no words beside the file".into(),
        }
    }

    /// The place of a sheet: from the foot upright, from the right on a phone on its side, a column on a desk.
    fn sheet_rect(r: Rect, tall: f32) -> Rect {
        if r.w < 700.0 {
            let h = tall.min(r.h * 0.8).max(r.h * 0.5);
            Rect::new(r.x - 12.0, r.y + r.h - h, r.w + 24.0, h)
        } else {
            let w = if r.w < 1100.0 { (r.w * 0.56).min(520.0) } else { 460.0 };
            Rect::new(r.x + r.w - w + 16.0, r.y - 16.0, w, r.h + 16.0)
        }
    }

    fn sheet_ground(p: &mut Painter, s: &mut State, sh: Rect) -> Rect {
        p.layer();
        // Darker than the chips on it, so each control stands out.
        p.glass(sh.x, sh.y, sh.w, sh.h, 18.0, fade(theme::WELL, 0xf4), 0, 1.0);
        p.outlined(sh.x, sh.y, sh.w, sh.h, 18.0, 0, 1.0, theme::BORDER);
        hit(s, sh, Target::Prepare(t(Ib::Sheet)));
        chip(p, s, Rect::new(sh.x + sh.w - 92.0, sh.y + 10.0, 80.0, GOOD), "CLOSE", false, t(Ib::Close));
        Rect::new(sh.x + 18.0, sh.y + 18.0, sh.w - 36.0, sh.h - 30.0)
    }

    /// Chips from `x` along `y`, wrapping within `r`; returns the foot of the last line.
    fn wrapped(p: &mut Painter, s: &mut State, r: Rect, mut y: f32, items: &[(String, bool, Ib)]) -> f32 {
        let mut x = r.x;
        for (label, on, b) in items {
            let w = (p.text_width(CAP, label) + 32.0).max(GOOD).min(r.w);
            if x > r.x && x + w > r.x + r.w {
                x = r.x;
                y += GOOD + 8.0;
            }
            chip(p, s, Rect::new(x, y, w, GOOD), label, *on, t(*b));
            x += w + 8.0;
        }
        y + GOOD
    }

    fn fix_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some((i, row)) = self.inbox.walk else { return };
        let Some(e) = s.entries.get(row) else {
            self.inbox.walk = None;
            return;
        };
        let (title, artist) = (e.title.to_string(), e.artist.to_string());
        let sh = Self::sheet_rect(r, 380.0);
        let c = Self::sheet_ground(p, s, sh);
        let rows: Vec<usize> = self.inbox.needs.iter().filter(|n| n.has(i)).map(|n| n.row).collect();
        let at = rows.iter().position(|&x| x == row).map_or(0, |k| k + 1);
        let label = format!("{}   {at} OF {}", i.name().to_uppercase(), rows.len());
        p.text_in(c.x, c.y + 14.0, c.w - 90.0, Style { colour: ACCENT, ..CAP }, &label);
        p.text_in(c.x, c.y + 44.0, c.w - 90.0, TITLE, &title);
        p.text_in(c.x, c.y + 64.0, c.w, NOTE, if artist.is_empty() { "no artist" } else { &artist });
        p.text_in(c.x, c.y + 90.0, c.w, LINE, &self.detail(s, i, row));
        p.text_in(c.x, c.y + 108.0, c.w, NOTE, i.why());
        let path = path_of(s, row);
        let mapped = path.as_deref().and_then(maps::get).is_some();
        let differs = path.as_deref().is_some_and(|x| self.key_differs(s, x));
        let mut items: Vec<(String, bool, Ib)> = tools(i, mapped, differs)
            .iter()
            .enumerate()
            .map(|(k, x)| (x.label().to_string(), k == 0, Ib::Tool(k as u8)))
            .collect();
        if i == Issue::Unmapped {
            let st = maps::status();
            if matches!(st.rule, Some(Rule::Stop("the phone is warm"))) && st.push < Push::Warm {
                items.push(("MAP ANYWAY, WARM".into(), false, Ib::Warm));
            }
        }
        let y = Self::wrapped(p, s, c, c.y + 124.0, &items);
        let fine = if i == Issue::Conflict { "KEEP WHAT WAS HEARD" } else { "IT'S FINE" };
        Self::wrapped(p, s, c, y + 12.0, &[(fine.into(), false, Ib::Fine), ("SKIP".into(), false, Ib::Skip)]);
    }

    fn auto_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let n = usize::from(self.inbox.preset.unwrap_or(0)) % PRESETS.len();
        let sh = Self::sheet_rect(r, 400.0);
        let c = Self::sheet_ground(p, s, sh);
        p.text_in(c.x, c.y + 24.0, c.w - 100.0, TITLE, "Auto-fix all");
        let items: Vec<(String, bool, Ib)> =
            PRESETS.iter().enumerate().map(|(k, (name, _))| (name.to_string(), k == n, Ib::Preset(k as u8))).collect();
        let mut y = Self::wrapped(p, s, c, c.y + 44.0, &items) + 24.0;
        let rate_ok = |row: usize| {
            path_of(s, row)
                .is_some_and(|x| maps::get(&x).is_some() && model::facts(&x).is_some_and(|f| f.rate.is_some()))
        };
        for &i in PRESETS[n].1 {
            let count = self.count(i);
            let line = match i {
                Issue::Unmapped => format!("Maps {count} songs now, past the holds but not past a warm phone"),
                Issue::NoCues => {
                    let ready = self.inbox.needs.iter().filter(|x| x.has(i) && rate_ok(x.row)).count();
                    format!("Puts cues on the parts of {ready} songs; the rest once mapped")
                }
                Issue::NoLyrics => format!("Looks online for the words of {count} songs, one at a time"),
                _ => continue,
            };
            p.text_in(c.x, y, c.w, LINE, &line);
            y += 22.0;
        }
        p.text_in(c.x, y + 4.0, c.w, NOTE, "Grids, keys, tags and duplicates need your ear: Fix next walks them.");
        let go = Rect::new(c.x, (y + 24.0).min(c.y + c.h - GOOD - 4.0), c.w.min(260.0), GOOD + 4.0);
        p.rect(go.x, go.y, go.w, go.h, go.h * 0.5, ACCENT);
        theme::centred(p, go, Style { colour: rgb(0x151329), ..TITLE }, "Fix them");
        hit(s, go, Target::Prepare(t(Ib::Go)));
    }

    /// The jobs sheet, over any section of Prepare: every kind of background work and why it waits.
    pub(super) fn jobs_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        use djsugar_engine::background as bg;
        if !self.inbox.jobs {
            return;
        }
        let sh = Self::sheet_rect(Rect::new(r.x + 12.0, r.y + 16.0, r.w - 24.0, r.h - 16.0), 520.0);
        let c = Self::sheet_ground(p, s, sh);
        p.text_in(c.x, c.y + 24.0, c.w - 100.0, TITLE, "Background jobs");
        let st = maps::status();
        let (done, wanted) = maps::progress();
        let mut y = c.y + 60.0;
        p.text_in(c.x, y, c.w, LINE, &maps_line(&st));
        y += 18.0;
        let doing = st
            .doing
            .as_deref()
            .and_then(|d| s.entries.iter().find(|e| e.path() == Some(d)))
            .map(|e| format!("now: {}", e.title));
        p.text_in(
            c.x,
            y,
            c.w,
            NOTE,
            &format!("{done} of {wanted} songs mapped{}", doing.map(|d| format!(", {d}")).unwrap_or_default()),
        );
        y += 12.0;
        if wanted > 0 {
            p.rect(c.x, y, c.w, 4.0, 2.0, theme::RAISED);
            p.rect(c.x, y, c.w * done as f32 / wanted as f32, 4.0, 2.0, ACCENT);
        }
        y += 14.0;
        let mut items = vec![
            ("MAP NOW".to_string(), st.push != Push::None, Ib::MapWaiting),
            ("MAP THIS SET".into(), false, Ib::MapSet),
            ("MAP ALL".into(), false, Ib::MapAll),
        ];
        let warm = matches!(st.rule, Some(Rule::Stop("the phone is warm")));
        if warm && st.push < Push::Warm {
            items.push(("MAP ANYWAY, WARM".into(), false, Ib::Warm));
        }
        if st.push != Push::None {
            items.push(("LET IT WAIT".into(), false, Ib::Calm));
        }
        y = Self::wrapped(p, s, c, y, &items) + 8.0;
        if warm {
            p.text_in(
                c.x,
                y + 10.0,
                c.w,
                Style { colour: WARN, ..NOTE },
                "Mapping on a warm phone can slow the decks; it stops when hot.",
            );
            y += 20.0;
        }
        y += 18.0;
        for (work, holds, waiting) in bg::turns() {
            let name = match work {
                bg::Work::Beats => "Beats",
                bg::Work::Stems => "Stems",
                bg::Work::Words => "Words timed to the singing",
                bg::Work::Sound => "Better sound",
                bg::Work::Maps => continue,
                bg::Work::SoundAhead => "Better sound ahead",
            };
            let state = match (holds, waiting) {
                (true, 0) => "working".to_string(),
                (true, n) => format!("working, {n} more waiting"),
                (false, 0) => "idle".into(),
                (false, n) => format!("{n} waiting their turn"),
            };
            if y + 20.0 > c.y + c.h {
                return;
            }
            p.text_in(c.x, y, c.w * 0.5, LINE, name);
            p.text_in(c.x + c.w * 0.5, y, c.w * 0.5, NOTE, &state);
            y += 22.0;
        }
        let words = model::words::waiting();
        p.text_in(c.x, y, c.w * 0.5, LINE, "Words looked for online");
        p.text_in(
            c.x + c.w * 0.5,
            y,
            c.w * 0.5,
            NOTE,
            &if words == 0 { "idle".into() } else { format!("{words} waiting") },
        );
        y += 30.0;
        let mut why = Vec::new();
        if bg::held_for_heat() {
            why.push(format!("Heavy work waits for the phone to cool: {}", bg::heat_told()));
        }
        if bg::mix_under_way() {
            why.push("A mix is under way: work that can wait, waits".into());
        }
        if bg::stems_held_for_heat() {
            why.push("Stems are held for the heat".into());
        }
        for line in why {
            if y + 16.0 > c.y + c.h {
                break;
            }
            p.text_in(c.x, y, c.w, Style { colour: WARN, ..NOTE }, &line);
            y += 18.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_jobs_line_says_why_the_maps_wait_and_how_long_the_rest_takes() {
        let mut st = maps::Status { waiting: 4, rule: Some(Rule::Stop("the phone is warm")), ..Default::default() };
        assert_eq!(maps_line(&st), "Song maps: 4 waiting, held: the phone is warm");
        assert_eq!(maps_short(&st), "MAPS 4 HELD");
        st.rule = Some(Rule::Free);
        st.each_ms = Some(30_000);
        assert_eq!(maps_line(&st), "Song maps: 4 waiting, mapping, about 2 min left");
        st.rule = Some(Rule::Small("music is playing"));
        assert!(maps_line(&st).contains("one a minute: music is playing"));
        assert_eq!(maps_line(&maps::Status::default()), "Song maps: all made");
        assert_eq!(maps_short(&maps::Status::default()), "JOBS");
    }

    #[test]
    fn each_issue_offers_the_tool_that_fixes_it() {
        assert_eq!(tools(Issue::Unmapped, false, false), [Tool::MapNow]);
        assert_eq!(tools(Issue::NoCues, true, false)[0], Tool::PutCues);
        assert_eq!(tools(Issue::NoCues, false, false)[0], Tool::MapNow, "cues need a map first");
        assert_eq!(tools(Issue::Conflict, true, true)[0], Tool::CatalogueKey);
        assert_eq!(tools(Issue::Conflict, true, false), [Tool::OnDeck], "a tempo only: checked by ear");
        assert!(tools(Issue::Untagged, true, false).is_empty());
    }

    #[test]
    fn time_is_said_in_seconds_minutes_and_hours() {
        use std::time::Duration;
        assert_eq!(time_words(Duration::from_secs(42)), "42 s");
        assert_eq!(time_words(Duration::from_secs(61)), "2 min");
        assert_eq!(time_words(Duration::from_secs(3720)), "1 h 2 min");
    }
}
