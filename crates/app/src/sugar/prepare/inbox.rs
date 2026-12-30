//! Prepare's Inbox: library songs grouped by what they still need, "Fix next" walking them one at a time with
//! the right tool open, "Auto-fix all" for what needs no ear, and the jobs sheet saying what runs, why it is
//! held and how long the rest will take, with "map now" past the holds.

use std::path::{Path, PathBuf};

use super::look::{self, Tone};
use super::{ACCENT, Prep, Prepare, TEXT, chip, empty, fade, hit};
use crate::prepare::autofix::{self, Act, Fix, Name, Names};
use crate::prepare::inbox::{self as model, Fine, ISSUES, Issue, Need};
use crate::prepare::map::{self as maps, Push, Rule};
use crate::prepare::notes::Note;
use crate::state::{State, Target, View};
use crate::store::Saved;
use crate::theme;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

/// The touch size of every control here.
const GOOD: f32 = 48.0;
const TITLE: Style = look::H2;
const LINE: Style = look::BODY;
const NOTE: Style = look::QUIET;
const CAP: Style = look::HEAD;
const COUNT: Style = Style::new(22.0, Weight::Bold, TEXT);
const WARN: u32 = rgb(0xffb74d);

/// What a press in the Inbox or the jobs sheet touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ib {
    /// An issue's card, by its place in [`ISSUES`].
    Card(u8),
    Back,
    /// A song of the open group, by its place in the library: Fix next from it.
    Row(usize),
    FixNext,
    /// Auto-fix every song, the open group's, or one song by its place in the library.
    AutoFix,
    AutoGroup,
    AutoRow(usize),
    Go,
    Undo,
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
    /// The Lyrics group: every song with words.
    Words,
    /// The lyrics editor for a song, by its place in the library.
    Edit(usize),
    Lyric(super::lyric::Lx),
}

/// Lines of "who, reason" put together by their reason, in the order first met.
fn by_reason(lines: &[String]) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for line in lines {
        let cut = ISSUES.iter().filter_map(|i| line.find(&format!(", {}", i.name()))).min();
        let (who, why) = cut.map_or(("", line.as_str()), |k| (&line[..k], &line[k + 2..]));
        match out.iter_mut().find(|(w, _)| w == why) {
            Some((_, v)) => v.push(who.to_string()),
            None => out.push((why.to_string(), vec![who.to_string()])),
        }
    }
    out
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
    EditWords,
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
            Tool::EditWords => "WRITE, IMPORT OR TIME THE WORDS",
        }
    }
}

/// The auto-fix sheet: planning, what it would change asked first, or what it did.
#[derive(Debug)]
enum Sheet {
    Working,
    Preview(Vec<Fix>),
    Done,
}

/// What one auto-fix changed, to put back.
#[derive(Debug)]
enum Undo {
    Saved(String, Saved),
    Fine(String, Issue),
    Name(String, Option<Name>, crate::library::Entry),
    /// A missing song found: its entry as it was, and the found file's marks before.
    Relink {
        to: String,
        was: Saved,
        entry: crate::library::Entry,
        merged: bool,
    },
    /// A copy moved to the bin, and what of it went to the kept one.
    Binned {
        key: String,
        kept: String,
        from: PathBuf,
        to: PathBuf,
        entry: crate::library::Entry,
        plays: Vec<u64>,
    },
    Lyrics(PathBuf),
    Note(String, Note),
    Tags(String, Vec<String>),
}

/// The last auto-fix's changes and its results in words.
#[derive(Debug, Default)]
struct Batch {
    undo: Vec<Undo>,
    fixed: Vec<String>,
    ear: Vec<String>,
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
    auto: Option<Sheet>,
    run: Option<autofix::Run>,
    /// The last auto-fix: what it did, to undo, and what it left for the ear.
    last: Option<Batch>,
    pub(super) jobs: bool,
    scroll: f32,
    area: Rect,
    pub(super) lyric: Option<Box<super::lyric::Lyric>>,
    /// The Lyrics group open: the songs with words beside them, by their place in the library.
    worded: Option<Vec<usize>>,
}

/// How wide the Inbox's LYRICS button is.
const LYRICS_W: f32 = 110.0;

fn t(b: Ib) -> Prep {
    Prep::Inbox(b)
}

fn path_of(s: &State, row: usize) -> Option<PathBuf> {
    s.entries.get(row)?.path().map(Path::to_path_buf)
}

/// A deck not playing, for a song to be checked on.
pub(super) fn free_deck(s: &State) -> usize {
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
        Issue::NoLyrics => vec![Tool::LookWords, Tool::EditWords],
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
                self.inbox.worded = None;
                self.inbox.open = ISSUES.get(usize::from(k)).copied();
                self.inbox.scroll = 0.0;
            }
            Ib::Back => {
                self.inbox.open = None;
                self.inbox.worded = None;
            }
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
            Ib::AutoFix => self.auto_fix(s, None, None),
            Ib::AutoGroup => self.auto_fix(s, self.inbox.open, None),
            Ib::AutoRow(row) => self.auto_fix(s, self.inbox.open, Some(row)),
            Ib::Go => {
                if let Some(Sheet::Preview(fixes)) = self.inbox.auto.take() {
                    self.apply(s, fixes);
                }
            }
            Ib::Undo => self.undo(s),
            Ib::Close => {
                self.inbox.walk = None;
                self.inbox.auto = None;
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
            Ib::Words => {
                let worded = |e: &crate::library::Entry| e.path().is_some_and(|p| p.with_extension("lrc").is_file());
                self.inbox.worded = Some((0..s.entries.len()).filter(|&r| worded(&s.entries[r])).collect());
                self.inbox.open = None;
                self.inbox.scroll = 0.0;
            }
            Ib::Edit(row) => self.lyric_open(s, row),
            Ib::Lyric(l) => self.lyric_press(s, l),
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
                let rate = model::facts(&path).and_then(|f| f.rate).map(f64::from);
                let heard = m.as_ref().zip(rate).map(|(m, r)| (f64::from(m.bpm), m.downbeat * r));
                let Some(grid) = model::facts(&path).and_then(|f| f.saved_grid()).or(heard) else { return };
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
            Tool::EditWords => {
                self.inbox.walk = None;
                return self.lyric_open(s, row);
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

    /// What the planner reads of a song, on this thread.
    fn song(&self, s: &State, row: usize, issues: u8) -> Option<autofix::Song> {
        let path = path_of(s, row)?;
        let key = path.to_string_lossy().into_owned();
        let e = &s.entries[row];
        let meta = crate::flow::perceive::profile(s, &key).and_then(|p| p.meta.as_ref());
        let genre = crate::flow::perceive::profile(s, &key).and_then(|p| p.tags().first()).map(|t| t.name.to_string());
        Some(autofix::Song {
            saved: s.store.get(&key).unwrap_or_default(),
            map: maps::get(&path),
            facts: model::facts(&path),
            cat: meta.map(|m| (m.bpm, djsugar_engine::key::Key::parse(&m.key))),
            year: meta.map_or(0, |m| m.year),
            genre: genre.unwrap_or_default(),
            plays: s.plays.count(&key),
            artist: e.artist.to_string(),
            title: e.title.to_string(),
            issues,
            key,
            path,
        })
    }

    /// Auto-fixes every song, those of one issue, or one song, on a worker; copies of a song come along.
    fn auto_fix(&mut self, s: &mut State, only: Option<Issue>, row: Option<usize>) {
        if self.inbox.run.is_some() {
            return;
        }
        self.inbox_refresh_now(s);
        let wanted = only.map_or(u8::MAX, Issue::bit);
        let mut picked: Vec<Need> = self
            .inbox
            .needs
            .iter()
            .filter(|n| row.is_none_or(|r| n.row == r) && n.issues & wanted != 0)
            .map(|n| Need { issues: if row.is_some() { n.issues } else { n.issues & wanted }, ..*n })
            .collect();
        let name = |r: usize| crate::library::fold(&format!("{}\u{1}{}", s.entries[r].artist, s.entries[r].title));
        let twins: Vec<String> = picked.iter().filter(|n| n.has(Issue::Duplicate)).map(|n| name(n.row)).collect();
        for n in &self.inbox.needs {
            if n.has(Issue::Duplicate) && twins.contains(&name(n.row)) && !picked.iter().any(|p| p.row == n.row) {
                picked.push(Need { issues: Issue::Duplicate.bit(), ..*n });
            }
        }
        let songs: Vec<autofix::Song> = picked.iter().filter_map(|n| self.song(s, n.row, n.issues)).collect();
        if songs.is_empty() {
            s.toast = Some(("Nothing to auto-fix".into(), crate::clock::now()));
            return;
        }
        // The songs folder of crate::mods joins these once it is on this branch.
        let mut roots = crate::library::scan_roots();
        for d in s.entries.iter().filter_map(|e| e.path()?.parent()) {
            if !roots.iter().any(|r| d.starts_with(r)) {
                roots.retain(|r| !r.starts_with(d));
                roots.push(d.to_path_buf());
            }
        }
        crate::log::note(&format!("inbox: auto-fix plans {} songs", songs.len()));
        self.inbox.walk = None;
        self.inbox.auto = Some(Sheet::Working);
        self.inbox.run = Some(autofix::Run::start(songs, roots));
        self.auto_poll(s);
    }

    /// Takes a finished plan: asked first when it writes over what cannot be looked up again, else applied.
    fn auto_poll(&mut self, s: &mut State) {
        let Some(fixes) = self.inbox.run.as_ref().and_then(autofix::Run::take) else { return };
        self.inbox.run = None;
        if fixes.iter().any(Fix::bold) {
            self.inbox.auto = Some(Sheet::Preview(fixes));
        } else {
            self.apply(s, fixes);
        }
    }

    /// Where the song of `key` is in the library.
    fn row_of(s: &State, key: &str) -> Option<usize> {
        s.entries.iter().position(|e| e.path().is_some_and(|p| p.to_string_lossy() == key))
    }

    fn title_of(s: &State, key: &str) -> String {
        Self::row_of(s, key).map_or_else(|| key.to_string(), |r| s.entries[r].title.to_string())
    }

    /// Makes the planned fixes, through every store they touch, each written to the disk before it returns.
    fn apply(&mut self, s: &mut State, fixes: Vec<Fix>) {
        let mut b = Batch::default();
        let mut saved: Vec<(String, Saved)> = Vec::new();
        let mut names = Names::load();
        let (mut named, mut mapped) = (false, Vec::new());
        let write = s.settings.on(crate::settings::Opt::WriteTags);
        let (mut moves, mut keeps) = (Vec::new(), Vec::new());
        for f in fixes {
            let who = Self::title_of(s, &f.key);
            let act = match f.act {
                Err(why) => {
                    b.ear.push(format!("{who}, {}: {why}", f.issue.name()));
                    continue;
                }
                Ok(a) => a,
            };
            b.fixed.push(format!("{who}, {}: {}", f.issue.name(), f.said));
            match act {
                Act::Save(new) => {
                    let at = saved.iter().position(|x| x.0 == f.key);
                    let cur = at.map_or_else(|| s.store.get(&f.key).unwrap_or_default(), |k| saved[k].1);
                    if at.is_none() {
                        b.undo.push(Undo::Saved(f.key.clone(), cur));
                    }
                    let next = match f.issue {
                        Issue::Grid => Saved { grid: new.grid, locked: new.locked, ..cur },
                        Issue::NoCues => Saved { cues: new.cues, ends: new.ends, ..cur },
                        _ => Saved { key: new.key, ..cur },
                    };
                    match at {
                        Some(k) => saved[k].1 = next,
                        None => saved.push((f.key, next)),
                    }
                }
                Act::Accept => {
                    if let Some(fine) = self.inbox.fine.as_mut() {
                        fine.mark(&f.key, f.issue);
                        b.undo.push(Undo::Fine(f.key, f.issue));
                    }
                }
                Act::Name(n, _) => {
                    let Some(row) = Self::row_of(s, &f.key) else { continue };
                    let e = s.entries[row].clone();
                    b.undo.push(Undo::Name(f.key.clone(), names.0.get(&f.key).cloned(), e.clone()));
                    let path = PathBuf::from(&f.key);
                    s.entries[row] = crate::library::file(path.clone(), &n.title, &n.artist, &e.folder);
                    if write {
                        autofix::write_into_file(&path, &n);
                    }
                    names.0.insert(f.key, n);
                    named = true;
                }
                Act::Map => mapped.push(PathBuf::from(&f.key)),
                Act::Ask => {
                    if let Some(row) = Self::row_of(s, &f.key) {
                        let (e, path) = (&s.entries[row], PathBuf::from(&f.key));
                        let secs = maps::get(&path).map_or(0.0, |m| m.duration);
                        model::words::ask(path, &e.artist, &e.title, secs);
                    }
                }
                Act::Relink(to) => moves.push((f.key, to)),
                Act::Keep(others) => keeps.push((f.key, others)),
            }
        }
        s.store.put_all(saved);
        for (from, to) in moves {
            self.relink(s, &from, &to, &mut b);
        }
        for (kept, others) in keeps {
            for o in others {
                self.bin(s, &kept, &o, &mut b);
            }
        }
        if named {
            names.save();
        }
        maps::now(&mapped, Push::Now);
        self.saved_now(s);
        crate::log::note(&format!("inbox: auto-fix made {} fixes, {} left for the ear", b.fixed.len(), b.ear.len()));
        self.inbox.last = Some(b);
        self.inbox.auto = Some(Sheet::Done);
        self.inbox_refresh_now(s);
    }

    /// Writes out what the stores were given and lists the library as it is now.
    fn saved_now(&self, s: &mut State) {
        crate::store::Store::flush();
        s.lib_rev += 1;
        // The list is kept in the cache folder, which a test shares with the one running it.
        if !cfg!(test) {
            let files: Vec<crate::library::Entry> = s.entries.iter().filter(|e| e.path().is_some()).cloned().collect();
            crate::library::keep_found(&[], &files);
        }
    }

    /// A missing song's entry, marks and analysis moved to the file found.
    fn relink(&mut self, s: &mut State, from: &str, to: &Path, b: &mut Batch) {
        let Some(row) = Self::row_of(s, from) else { return };
        let to_key = to.to_string_lossy().into_owned();
        let entry = s.entries[row].clone();
        djsugar_engine::cache::carry(Path::new(from), to, to);
        let was = s.store.get(&to_key).unwrap_or_default();
        let old = s.store.get(from).unwrap_or_default();
        let merged = Self::row_of(s, &to_key).is_some();
        if merged {
            s.entries.remove(row);
        } else {
            s.entries[row] = crate::library::file(to.to_path_buf(), &entry.title, &entry.artist, &entry.folder);
        }
        if was == Saved::default() {
            s.store.put(&to_key, old);
        }
        model::again(to);
        b.undo.push(Undo::Relink { to: to_key, was, entry, merged });
    }

    /// Moves a copy to the duplicates bin, its marks, plays, words, notes and tags given to the kept one.
    fn bin(&mut self, s: &mut State, kept: &str, other: &str, b: &mut Batch) {
        let Some(row) = Self::row_of(s, other) else { return };
        let from = PathBuf::from(other);
        let Some(to) = autofix::bin().and_then(|d| autofix::shift(&from, &d)) else {
            b.ear.push(format!("{}: could not be moved to the duplicates bin, kept", from.display()));
            return;
        };
        let (k, o) = (s.store.get(kept).unwrap_or_default(), s.store.get(other).unwrap_or_default());
        b.undo.push(Undo::Saved(kept.into(), k));
        let cued = k.cues.iter().any(Option::is_some);
        s.store.put(
            kept,
            Saved {
                grid: if k.locked { k.grid } else { o.grid.or(k.grid) },
                locked: k.locked || o.locked,
                cues: if cued { k.cues } else { o.cues },
                ends: if cued { k.ends } else { o.ends },
                colours: if cued { k.colours } else { o.colours },
                rating: k.rating.max(o.rating),
                colour: if k.colour == 0 { o.colour } else { k.colour },
                stage: k.stage.max(o.stage),
                key: k.key.or(o.key),
            },
        );
        let plays = s.plays.rekey(other, kept, None);
        let (lrc, kept_lrc) = (from.with_extension("lrc"), Path::new(kept).with_extension("lrc"));
        if lrc.is_file() && !kept_lrc.exists() && std::fs::copy(&lrc, &kept_lrc).is_ok() {
            b.undo.push(Undo::Lyrics(kept_lrc));
        }
        if lrc.is_file() {
            let _ = autofix::move_file(&lrc, &to.with_extension("lrc"));
        }
        let notes = self.find.marks.notes();
        let (kn, on) = (notes.get(kept), notes.get(other));
        if on != Note::default() {
            let mut m = kn.clone();
            for t in on.mark.tags.iter().filter(|t| !kn.mark.tags.contains(t)) {
                m.mark.tags.push(t.clone());
            }
            m.mark.energy = kn.mark.energy.or(on.mark.energy);
            m.mark.ready |= on.mark.ready;
            if m.comment.is_empty() {
                m.comment.clone_from(&on.comment);
            }
            if m.names.iter().all(String::is_empty) {
                m.names.clone_from(&on.names);
            }
            m.intro = m.intro.or(on.intro);
            m.outro = m.outro.or(on.outro);
            notes.put(kept, m);
            b.undo.push(Undo::Note(kept.into(), kn));
        }
        let mut lists = Vec::new();
        for (name, keys) in &mut s.tags {
            if keys.iter().any(|x| x == other) && !keys.iter().any(|x| x == kept) {
                keys.push(kept.into());
                lists.push(name.clone());
            }
        }
        if !lists.is_empty() {
            crate::store::save_tags(&s.tags);
            b.undo.push(Undo::Tags(kept.into(), lists));
        }
        let entry = s.entries.remove(row);
        b.undo.push(Undo::Binned { key: other.into(), kept: kept.into(), from, to, entry, plays });
    }

    /// Puts back everything the last auto-fix changed, newest first, and writes it out.
    fn undo(&mut self, s: &mut State) {
        let Some(b) = self.inbox.last.take() else { return };
        let mut names = Names::load();
        let n = b.undo.len();
        for u in b.undo.into_iter().rev() {
            match u {
                Undo::Saved(key, was) => s.store.put(&key, was),
                Undo::Fine(key, i) => {
                    if let Some(f) = self.inbox.fine.as_mut() {
                        f.unmark(&key, i);
                    }
                }
                Undo::Name(key, was, entry) => {
                    match was {
                        Some(w) => names.0.insert(key.clone(), w),
                        None => names.0.remove(&key),
                    };
                    if let Some(row) = Self::row_of(s, &key) {
                        s.entries[row] = entry;
                    }
                }
                Undo::Relink { to, was, entry, merged } => {
                    s.store.put(&to, was);
                    match Self::row_of(s, &to) {
                        Some(row) if !merged => s.entries[row] = entry,
                        _ => s.entries.push(entry),
                    }
                }
                Undo::Binned { key, kept, from, to, entry, plays } => {
                    if autofix::move_file(&to, &from) {
                        let _ = autofix::move_file(&to.with_extension("lrc"), &from.with_extension("lrc"));
                        s.entries.push(entry);
                        s.plays.rekey(&kept, &key, Some(&plays));
                    }
                }
                Undo::Lyrics(p) => {
                    let _ = std::fs::remove_file(p);
                }
                Undo::Note(key, was) => self.find.marks.notes().put(&key, was),
                Undo::Tags(key, lists) => {
                    for (name, keys) in &mut s.tags {
                        if lists.contains(name) {
                            keys.retain(|k| *k != key);
                        }
                    }
                    crate::store::save_tags(&s.tags);
                }
            }
        }
        names.save();
        self.saved_now(s);
        self.inbox.auto = None;
        s.toast = Some((format!("Auto-fix undone: {n} changes put back"), crate::clock::now()));
        self.inbox_refresh_now(s);
    }

    /// What the online looks came back with: a name for a song with none, and words not found, for the ear.
    fn take_told(&mut self, s: &mut State) {
        let told = model::words::told();
        if told.is_empty() {
            return;
        }
        let mut names = Names::load();
        let b = self.inbox.last.get_or_insert_with(Batch::default);
        for (path, got, named) in told {
            let key = path.to_string_lossy().into_owned();
            let Some(row) = Self::row_of(s, &key) else { continue };
            let e = s.entries[row].clone();
            if !got {
                b.ear.push(format!(
                    "{}, No lyrics: none online; by ear the app times words, it does not write them",
                    e.title
                ));
            }
            let untagged = e.artist.trim().is_empty() || model::coded(&e.title);
            if let Some((artist, title)) = named.filter(|(a, t)| untagged && !a.is_empty() && !t.is_empty()) {
                b.undo.push(Undo::Name(key.clone(), names.0.get(&key).cloned(), e.clone()));
                b.fixed.push(format!("{title}, Untagged: named by its words' site as {artist} - {title}"));
                s.entries[row] = crate::library::file(path, &title, &artist, &e.folder);
                names.0.insert(key, Name { artist, title, ..Name::default() });
            }
        }
        names.save();
        self.saved_now(s);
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
        self.auto_poll(s);
        self.take_told(s);
        self.inbox_refresh(s);
        let pad = if r.w < 700.0 { 12.0 } else { 16.0 };
        let r = Rect::new(r.x + pad, r.y + pad, r.w - pad * 2.0, r.h - pad);
        self.inbox.area = r;
        if self.lyric_paint(p, s, r) {
            return;
        }
        // What the Inbox is for, first: one song at a time, or all that need no ear at once.
        let total = self.inbox.needs.len();
        let mut x = r.x;
        let lead = if total > 0 { Tone::Lead } else { Tone::Plain };
        let words = if self.inbox.worded.is_some() { Tone::On } else { Tone::Plain };
        for (label, tone, b) in
            [("FIX NEXT", lead, Ib::FixNext), ("AUTO-FIX ALL", Tone::Plain, Ib::AutoFix), ("LYRICS", words, Ib::Words)]
        {
            let w = look::button_w(p, label).max(LYRICS_W);
            look::button(p, s, Rect::new(x, r.y, w, GOOD), label, tone, t(b));
            x += w + look::GAP;
        }
        let say = if total == 0 { "Every song is ready".to_string() } else { format!("{total} songs need something") };
        p.text_in(x + look::GAP, r.y + GOOD * 0.5 + 5.0, (r.x + r.w - x - look::GAP).max(0.0), NOTE, &say);
        let y = r.y + GOOD + look::LOOSE;
        let body = Rect::new(r.x, y, r.w, r.y + r.h - y);
        match (self.inbox.open, self.inbox.worded.is_some()) {
            (_, true) => self.worded(p, s, body),
            (Some(i), _) => self.group(p, s, body, i),
            (None, _) => self.cards(p, s, body),
        }
        if self.inbox.walk.is_some() {
            self.fix_sheet(p, s, r);
        } else if self.inbox.auto.is_some() {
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
        let ch = 88.0;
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
            let left = self.inbox.last.as_ref().map_or(0, |b| b.ear.iter().filter(|x| x.contains(i.name())).count());
            p.rect(c.x, c.y + 14.0, 4.0, c.h - 28.0, 2.0, if left == 0 { ACCENT } else { WARN });
            let count = self.inbox.counts[k].to_string();
            let nw = p.text_width(COUNT, &count);
            p.text(c.x + c.w - nw - 16.0, c.y + 34.0, COUNT, &count);
            p.text_in(c.x + 18.0, c.y + 30.0, c.w - nw - 44.0, TITLE, i.name());
            p.text_in(c.x + 18.0, c.y + 54.0, c.w - 34.0, NOTE, i.why());
            let how = if left == 0 { "Auto-fix can try these".to_string() } else { format!("{left} need your ear") };
            let colour = if left == 0 { ACCENT } else { WARN };
            p.text_in(c.x + 18.0, c.y + 74.0, c.w - 34.0, Style { colour, ..NOTE }, &how);
            hit(s, c, Target::Prepare(t(Ib::Card(k as u8))));
        }
    }

    fn group(&mut self, p: &mut Painter, s: &mut State, r: Rect, i: Issue) {
        chip(p, s, Rect::new(r.x, r.y, 92.0, GOOD), "< ALL", false, t(Ib::Back));
        let aw = 160.0_f32.min(r.w * 0.4);
        let room = r.w - 104.0 - aw - 8.0;
        p.text_in(r.x + 104.0, r.y + 22.0, room, TITLE, &format!("{}  {}", i.name(), self.count(i)));
        p.text_in(r.x + 104.0, r.y + 40.0, room, NOTE, i.why());
        chip(p, s, Rect::new(r.x + r.w - aw, r.y, aw, GOOD), "AUTO-FIX THESE", false, t(Ib::AutoGroup));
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
            p.text_in(b.x + 14.0, b.y + 22.0, b.w - 210.0, LINE, &e.title);
            let artist = if e.artist.is_empty() { "no artist" } else { &e.artist };
            p.text_in(b.x + 14.0, b.y + 41.0, b.w - 210.0, NOTE, &format!("{artist} - {detail}"));
            hit(s, b, Target::Prepare(t(Ib::Row(row))));
            let aw = look::button_w(p, "AUTO-FIX");
            let fix = Rect::new(b.x + b.w - aw - 4.0, b.y + 4.0, aw, GOOD);
            look::button(p, s, fix, "AUTO-FIX", Tone::Plain, t(Ib::AutoRow(row)));
            if i == Issue::NoLyrics {
                let ew = look::button_w(p, "WRITE");
                look::button(
                    p,
                    s,
                    Rect::new(fix.x - ew - 8.0, fix.y, ew, GOOD),
                    "WRITE",
                    Tone::Plain,
                    t(Ib::Edit(row)),
                );
            }
        }
    }

    /// The Lyrics group: every song with words beside it, each opened in the lyrics editor.
    fn worded(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let rows = self.inbox.worded.clone().unwrap_or_default();
        chip(p, s, Rect::new(r.x, r.y, 92.0, GOOD), "< ALL", false, t(Ib::Back));
        p.text_in(r.x + 104.0, r.y + 22.0, r.w - 104.0, TITLE, &format!("Lyrics  {}", rows.len()));
        let why = "Songs with words: edit them, time them, check them, import or export them";
        p.text_in(r.x + 104.0, r.y + 40.0, r.w - 104.0, NOTE, why);
        let list = Rect::new(r.x, r.y + GOOD + 10.0, r.w, r.h - GOOD - 10.0);
        if rows.is_empty() {
            let say = "No song has words yet. A song in No lyrics opens the editor from its LYRICS button.";
            p.text_in(list.x, list.y + 20.0, list.w, NOTE, say);
            return;
        }
        let rh = 60.0;
        self.inbox.scroll = self.inbox.scroll.min((rows.len() as f32 * rh - list.h).max(0.0));
        let first = (self.inbox.scroll / rh) as usize;
        for (k, &row) in rows.iter().enumerate().skip(first) {
            let y = list.y + k as f32 * rh - self.inbox.scroll;
            if y + rh > list.y + list.h + 0.5 {
                break;
            }
            let Some(e) = s.entries.get(row) else { continue };
            let b = Rect::new(list.x, y, list.w, rh - 4.0);
            let pressed = s.pressed(Target::Prepare(t(Ib::Edit(row))));
            p.rect(b.x, b.y, b.w, b.h, 10.0, if pressed { theme::PRESSED } else { theme::PANEL });
            p.text_in(b.x + 14.0, b.y + 22.0, b.w - 110.0, LINE, &e.title);
            let mine = e.path().is_some_and(crate::lyrics::edit::edited);
            let artist = if e.artist.is_empty() { "no artist" } else { &e.artist };
            let how = if mine { "your own edit" } else { "words found for it" };
            p.text_in(b.x + 14.0, b.y + 41.0, b.w - 110.0, NOTE, &format!("{artist} - {how}"));
            let edit = Rect::new(b.x + b.w - 84.0, b.y + 4.0, 76.0, b.h - 8.0);
            theme::centred(p, edit, Style { colour: ACCENT, ..CAP }, "EDIT");
            hit(s, b, Target::Prepare(t(Ib::Edit(row))));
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

    /// The place of a sheet: from the right on a phone on its side, a column on a desk.
    fn sheet_rect(r: Rect) -> Rect {
        let w = if r.w < 1100.0 { (r.w * 0.56).min(520.0) } else { 460.0 };
        Rect::new(r.x + r.w - w + 16.0, r.y - 16.0, w, r.h + 16.0)
    }

    fn sheet_ground(p: &mut Painter, s: &mut State, sh: Rect) -> Rect {
        p.layer();
        // Darker than the chips on it, so each control stands out.
        p.glass(sh.x, sh.y, sh.w, sh.h, 18.0, fade(theme::WELL, 0xf4), 0, 1.0);
        p.outlined(sh.x, sh.y, sh.w, sh.h, 18.0, 0, 1.0, theme::BORDER);
        hit(s, sh, Target::Prepare(t(Ib::Sheet)));
        let cw = look::button_w(p, "CLOSE");
        look::button(
            p,
            s,
            Rect::new(sh.x + sh.w - cw - 12.0, sh.y + 10.0, cw, GOOD),
            "CLOSE",
            Tone::Plain,
            t(Ib::Close),
        );
        Rect::new(sh.x + 18.0, sh.y + 18.0, sh.w - 36.0, sh.h - 30.0)
    }

    /// Chips from `x` along `y`, wrapping within `r`; returns the foot of the last line.
    fn wrapped(p: &mut Painter, s: &mut State, r: Rect, mut y: f32, items: &[(String, bool, Ib)]) -> f32 {
        let mut x = r.x;
        for (label, on, b) in items {
            let w = look::button_w(p, label).min(r.w);
            if x > r.x && x + w > r.x + r.w {
                x = r.x;
                y += GOOD + 8.0;
            }
            let tone = if *on { Tone::Lead } else { Tone::Plain };
            look::button(p, s, Rect::new(x, y, w, GOOD), label, tone, t(*b));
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
        let sh = Self::sheet_rect(r);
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

    /// Auto-fix's sheet: how far the plan is, what it would change before it does, or what it did and left.
    fn auto_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let sh = Self::sheet_rect(r);
        let c = Self::sheet_ground(p, s, sh);
        let foot = c.y + c.h - GOOD - 8.0;
        let lines = |p: &mut Painter, y: &mut f32, style: Style, items: &[String], limit: f32| {
            for (k, line) in items.iter().enumerate() {
                if *y + 18.0 > limit {
                    p.text_in(c.x, *y, c.w, NOTE, &format!("and {} more", items.len() - k));
                    *y += 18.0;
                    return;
                }
                p.text_in(c.x, *y, c.w, style, line);
                *y += 18.0;
            }
        };
        match &self.inbox.auto {
            Some(Sheet::Working) | None => {
                p.text_in(c.x, c.y + 24.0, c.w - 100.0, TITLE, "Auto-fix");
                let (done, all) = self.inbox.run.as_ref().map_or((0, 0), |r| {
                    (
                        r.progress.done.load(std::sync::atomic::Ordering::Relaxed),
                        r.progress.all.load(std::sync::atomic::Ordering::Relaxed),
                    )
                });
                p.text_in(c.x, c.y + 60.0, c.w, LINE, &format!("Looking at {done} of {all} songs"));
                p.rect(c.x, c.y + 72.0, c.w, 4.0, 2.0, theme::RAISED);
                p.rect(c.x, c.y + 72.0, c.w * done as f32 / all.max(1) as f32, 4.0, 2.0, ACCENT);
                p.text_in(c.x, c.y + 96.0, c.w, NOTE, "It waits while the phone is warm or a mix plays.");
            }
            Some(Sheet::Preview(fixes)) => {
                p.text_in(c.x, c.y + 24.0, c.w - 100.0, TITLE, "Before Auto-fix changes these");
                let bold: Vec<String> = fixes.iter().filter(|f| f.bold()).map(|f| f.said.clone()).collect();
                let rest = fixes.iter().filter(|f| !f.bold() && f.act.is_ok()).count();
                let ear = fixes.iter().filter(|f| f.act.is_err()).count();
                let mut y = c.y + 60.0;
                lines(p, &mut y, LINE, &bold, foot - 40.0);
                let say = format!("And {rest} other fixes; {ear} need your ear. Undo puts it all back.");
                p.text_in(c.x, y + 8.0, c.w, NOTE, &say);
                let go = Rect::new(c.x, foot, c.w.min(260.0), GOOD);
                look::button(p, s, go, "APPLY", Tone::Lead, t(Ib::Go));
            }
            Some(Sheet::Done) => {
                p.text_in(c.x, c.y + 24.0, c.w - 100.0, TITLE, "Auto-fix done");
                let Some(b) = &self.inbox.last else { return };
                let mut y = c.y + 60.0;
                p.text_in(c.x, y, c.w, Style { colour: ACCENT, ..CAP }, &format!("FIXED {}", b.fixed.len()));
                y += 20.0;
                let half = c.y + (c.h - GOOD) * 0.55;
                lines(p, &mut y, LINE, &b.fixed, half);
                y += 8.0;
                p.text_in(c.x, y, c.w, Style { colour: WARN, ..CAP }, &format!("NEED YOUR EAR {}", b.ear.len()));
                y += 20.0;
                // One line per reason with how many, the songs' names under it, so forty alike read as one.
                for (why, who) in by_reason(&b.ear) {
                    if y + 40.0 > foot - 8.0 {
                        break;
                    }
                    p.text_in(c.x, y, c.w, LINE, &format!("{}  {why}", who.len()));
                    let who: Vec<String> = who.into_iter().filter(|w| !w.is_empty()).collect();
                    let names = match who.len() {
                        0..=3 => who.join(", "),
                        n => format!("{} and {} more", who[..3].join(", "), n - 3),
                    };
                    p.text_in(c.x, y + 17.0, c.w, NOTE, &names);
                    y += 40.0;
                }
                if !b.undo.is_empty() {
                    chip(p, s, Rect::new(c.x, foot, 140.0, GOOD), "UNDO", false, t(Ib::Undo));
                }
            }
        }
    }

    /// The jobs sheet, over any section of Prepare: every kind of background work and why it waits.
    pub(super) fn jobs_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        use djsugar_engine::background as bg;
        if !self.inbox.jobs {
            return;
        }
        let sh = Self::sheet_rect(Rect::new(r.x + 12.0, r.y + 16.0, r.w - 24.0, r.h - 16.0));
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
    use crate::prepare::inbox::Facts;
    use crate::sugar::prepare::tests::{frame, state};
    use crate::sugar::prepare::{INBOX, made_map};

    const SIZE: (f32, f32) = (1366.0, 768.0);

    /// A folder of the test's own that the stores write to, as the app's data folder.
    fn kept(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("djsugar-autofix-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        crate::store::keep_in(Some(d.clone()));
        d
    }

    fn done(d: PathBuf) {
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(d);
    }

    fn press(s: &mut State, p: &mut Painter, b: Ib) {
        s.prepare_press(Prep::Inbox(b));
        frame(s, p, SIZE.0, SIZE.1);
    }

    fn open_inbox(s: &mut State, p: &mut Painter) {
        s.prepare_press(Prep::Section(INBOX));
        frame(s, p, SIZE.0, SIZE.1);
    }

    fn card(i: Issue) -> Ib {
        Ib::Card(ISSUES.iter().position(|&x| x == i).unwrap() as u8)
    }

    /// Two mapped songs with no cues: the first's beats mostly on its grid, the second's not.
    fn two_songs(d: &Path) -> (State, Painter, Vec<PathBuf>) {
        let (mut s, mut p) = state(0, SIZE.0, SIZE.1);
        let paths: Vec<PathBuf> = (0..2).map(|i| d.join(format!("music/auto{i}.mp3"))).collect();
        for (i, (path, fit)) in paths.iter().zip([0.5, 0.2]).enumerate() {
            let m = made_map(i);
            let grid = Some((f64::from(m.bpm), 0.5));
            crate::prepare::map::put(path, m);
            let f = Facts { there: true, grid, unsure: true, fit, lyrics: true, rate: Some(44_100), drifts: false };
            model::put(path, f);
            s.entries.push(crate::library::file(path.clone(), &format!("Auto {i}"), "Someone", "Music"));
        }
        open_inbox(&mut s, &mut p);
        (s, p, paths)
    }

    fn on_disk(p: &Path) -> Saved {
        crate::store::Store::open().get(&p.to_string_lossy()).unwrap_or_default()
    }

    #[test]
    fn auto_fix_all_locks_a_sure_grid_puts_cues_on_and_says_why_an_unsure_grid_waits_all_kept_on_disk() {
        let d = kept("all");
        let (mut s, mut p, paths) = two_songs(&d);
        press(&mut s, &mut p, Ib::AutoFix);
        assert!(matches!(s.prepare.inbox.auto, Some(Sheet::Done)), "nothing bold: applied at once");
        let (sure, unsure) = (on_disk(&paths[0]), on_disk(&paths[1]));
        assert!(sure.locked && sure.grid.is_some_and(|g| (g.1 - 0.5 * 44_100.0).abs() < 1.0), "{sure:?}");
        assert!(sure.cues[0].is_some() && unsure.cues[0].is_some(), "cues on both, read back from the disk");
        assert!(!unsure.locked, "an unsure grid is left for the ear");
        let b = s.prepare.inbox.last.as_ref().unwrap();
        assert!(b.ear.iter().any(|x| x.contains("Auto 1") && x.contains("20%")), "{:?}", b.ear);
        assert!(s.hits.iter().any(|h| h.target == Target::Prepare(t(Ib::Undo))), "undo is offered");
        done(d);
    }

    #[test]
    fn auto_fix_these_fixes_only_the_open_group() {
        let d = kept("group");
        let (mut s, mut p, paths) = two_songs(&d);
        press(&mut s, &mut p, card(Issue::Grid));
        press(&mut s, &mut p, Ib::AutoGroup);
        let sure = on_disk(&paths[0]);
        assert!(sure.locked, "the grid is fixed");
        assert!(sure.cues.iter().all(Option::is_none), "cues belong to another group");
        done(d);
    }

    #[test]
    fn a_song_rows_auto_fix_fixes_that_song_alone() {
        let d = kept("row");
        let (mut s, mut p, paths) = two_songs(&d);
        press(&mut s, &mut p, card(Issue::NoCues));
        assert!(s.hits.iter().any(|h| h.target == Target::Prepare(t(Ib::AutoRow(1)))), "each row has its button");
        press(&mut s, &mut p, Ib::AutoRow(1));
        assert!(on_disk(&paths[1]).cues[0].is_some(), "the song pressed has cues");
        assert!(on_disk(&paths[0]).cues.iter().all(Option::is_none), "the other is left as it was");
        done(d);
    }

    #[test]
    fn undo_puts_the_last_auto_fix_back_on_disk_too() {
        let d = kept("undo");
        let (mut s, mut p, paths) = two_songs(&d);
        press(&mut s, &mut p, Ib::AutoFix);
        assert!(on_disk(&paths[0]).locked);
        press(&mut s, &mut p, Ib::Undo);
        let back = on_disk(&paths[0]);
        assert!(!back.locked && back.cues.iter().all(Option::is_none), "{back:?}");
        assert!(s.prepare.inbox.last.is_none(), "one batch is undone once");
        done(d);
    }

    #[test]
    fn copies_are_shown_first_then_one_is_kept_with_both_plays_the_other_binned_and_undo_brings_it_back() {
        let d = kept("dups");
        let (mut s, mut p) = state(0, SIZE.0, SIZE.1);
        std::fs::create_dir_all(d.join("music")).unwrap();
        let paths: Vec<PathBuf> = ["a.mp3", "b.mp3"].iter().map(|n| d.join("music").join(n)).collect();
        for path in &paths {
            std::fs::write(path, b"the same sound").unwrap();
            model::put(path, Facts { there: true, lyrics: true, ..Facts::default() });
            s.entries.push(crate::library::file(path.clone(), "One", "A", "Music"));
        }
        let keys: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let mut cued = Saved::default();
        cued.cues[0] = Some(10.0);
        s.store.put(&keys[0], cued);
        let (title, artist) = ("One".to_string(), "A".to_string());
        s.plays.add(crate::plays::Play { at: 7, decks: true, key: keys[1].clone(), title, artist });
        open_inbox(&mut s, &mut p);
        press(&mut s, &mut p, card(Issue::Duplicate));
        press(&mut s, &mut p, Ib::AutoGroup);
        assert!(matches!(s.prepare.inbox.auto, Some(Sheet::Preview(_))), "a copy binned is asked first");
        assert!(paths[1].is_file(), "nothing moved before Apply");
        press(&mut s, &mut p, Ib::Go);
        assert!(!paths[1].exists() && d.join("duplicates/b.mp3").is_file(), "moved to the bin, not deleted");
        assert_eq!(s.entries.iter().filter(|e| e.title.as_ref() == "One").count(), 1);
        assert_eq!(crate::plays::Plays::load().count(&keys[0]), 1, "its play went to the kept copy, on disk");
        assert!(on_disk(&paths[0]).cues[0].is_some(), "the copy with cues was kept");
        press(&mut s, &mut p, Ib::Undo);
        assert!(paths[1].is_file() && s.entries.len() == 2, "undo brings the copy back");
        assert_eq!(crate::plays::Plays::load().count(&keys[1]), 1);
        done(d);
    }

    #[test]
    fn a_missing_song_is_found_where_it_moved_and_keeps_its_cues_there_after_a_reload() {
        let d = kept("moved");
        let (mut s, mut p) = state(0, SIZE.0, SIZE.1);
        // Joined a name at a time, so the keys are spelt as the scan finds the files on Windows too.
        let music = d.join("music");
        let (gone, moved, other) =
            (d.join("old").join("Lost.mp3"), music.join("new").join("Lost.mp3"), music.join("Here.mp3"));
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
        std::fs::write(&moved, b"lost").unwrap();
        model::put(&gone, Facts { there: false, ..Facts::default() });
        model::put(&other, Facts { there: true, lyrics: true, ..Facts::default() });
        s.entries.push(crate::library::file(gone.clone(), "Lost", "A", "old"));
        s.entries.push(crate::library::file(other, "Here", "A", "Music"));
        let mut cued = Saved::default();
        cued.cues[2] = Some(99.0);
        s.store.put(&gone.to_string_lossy(), cued);
        open_inbox(&mut s, &mut p);
        press(&mut s, &mut p, card(Issue::Missing));
        press(&mut s, &mut p, Ib::AutoGroup);
        assert_eq!(s.entries[0].path(), Some(moved.as_path()), "the library points at the file found");
        assert_eq!(on_disk(&moved).cues[2], Some(99.0), "its cues moved with it, read back from the disk");
        done(d);
    }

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
    fn auto_fix_results_alike_are_told_once_with_their_count() {
        let lines: Vec<String> = ["Track 0, File missing: no file", "Track 1, File missing: no file", "odd line"]
            .iter()
            .map(|x| x.to_string())
            .collect();
        let g = by_reason(&lines);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0, "File missing: no file");
        assert_eq!(g[0].1, ["Track 0", "Track 1"]);
        assert_eq!(g[1], ("odd line".to_string(), vec![String::new()]));
    }

    #[test]
    fn time_is_said_in_seconds_minutes_and_hours() {
        use std::time::Duration;
        assert_eq!(time_words(Duration::from_secs(42)), "42 s");
        assert_eq!(time_words(Duration::from_secs(61)), "2 min");
        assert_eq!(time_words(Duration::from_secs(3720)), "1 h 2 min");
    }
}
