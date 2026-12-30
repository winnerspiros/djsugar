//! The Inbox's lyrics editor: the song's waveform with its parts on top and each line's start on it, the lines
//! below to edit, tap to time by line or by word, nudge, loop and slow down, timed by the aligner or checked
//! against the singing, and read from or written to files. It plays the song on a deck that is not playing.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use djsugar_engine::lyrics::Line;
use sugar_engine::Command;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{ACCENT, DIM, Prep, Prepare, TEXT, chip, fade, hit};
use crate::lyrics::edit::{self as ed, Doc, Flag, Format, Pick, Way};
use crate::state::{Key, Mods, State, Target};
use crate::theme;

const GOOD: f32 = 48.0;
const TITLE: Style = Style::new(15.0, Weight::Semibold, TEXT);
const LINE: Style = Style::new(13.0, Weight::Regular, TEXT);
const NOTE: Style = Style::new(11.0, Weight::Regular, DIM);
const CAP: Style = Style::new(10.0, Weight::Bold, DIM);
const WARN: u32 = rgb(0xffb74d);
/// Speeds to play at, the pitch kept.
const SPEEDS: [f64; 3] = [1.0, 0.75, 0.5];
const PAGES: [&str; 4] = ["TIME", "EDIT", "AUTO", "FILES"];
/// How close to a start, in points, a finger takes hold of it on the waveform.
const GRAB: f32 = 18.0;

/// What a press in the lyrics editor touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lx {
    Done,
    Play,
    Tap,
    Undo,
    Redo,
    Save,
    Page(u8),
    Wave,
    List,
    Row(usize),
    Word(usize, u16),
    ByWord,
    Loop,
    Speed(u8),
    /// The pick moved by so many milliseconds.
    Nudge(i16),
    /// Every line moved by so many milliseconds.
    All(i16),
    Edit,
    Add,
    Split,
    Merge,
    Delete,
    Part,
    TimeIt,
    Check,
    FixAll,
    Accept(usize),
    Import,
    Dropped,
    Export(u8),
    Share,
}

/// What a job on another thread came back with.
#[derive(Debug)]
enum Done {
    Timed(Result<(Vec<Line>, Way), String>),
    Checked(Result<Vec<Flag>, String>),
    Chosen(Result<Option<PathBuf>, String>),
    Saved(Result<bool, String>),
}

#[derive(Debug)]
pub struct Lyric {
    path: PathBuf,
    title: String,
    doc: Doc,
    pick: Pick,
    by_word: bool,
    looping: bool,
    speed: u8,
    page: u8,
    deck: usize,
    /// The deck's rate, its range and keylock as found, put back on leaving.
    was: (f64, f64, f64),
    pub typing: Option<usize>,
    pub text: String,
    flags: Vec<Flag>,
    job: Option<(Receiver<Done>, Arc<Mutex<String>>)>,
    status: String,
    scroll: f32,
    list: Rect,
    wave: Rect,
    /// The seconds the waveform shows.
    span: (f64, f64),
    grab: Option<Pick>,
    dropped: Option<PathBuf>,
}

fn t(l: Lx) -> Prep {
    Prep::Inbox(super::Ib::Lyric(l))
}

/// `t` as the list shows it.
fn stamp(t: Option<f64>) -> String {
    match t {
        Some(t) => format!("{}:{:05.2}", (t / 60.0) as u32, t % 60.0),
        None => "--:--.--".into(),
    }
}

impl Lyric {
    /// The editor for the library's song `row`, played on a deck that is not playing.
    pub fn open(s: &mut State, row: usize) -> Option<Self> {
        let e = s.entries.get(row)?;
        let path = e.path()?.to_path_buf();
        let title = if e.artist.is_empty() { e.title.to_string() } else { format!("{} - {}", e.artist, e.title) };
        let holds = |s: &State, d: usize| s.decks[d].loaded.as_ref().is_some_and(|l| l.entry.path() == Some(&path));
        let deck = match (0..s.decks.len()).find(|&d| holds(s, d)) {
            Some(d) => d,
            None => {
                let d = super::inbox::free_deck(s);
                s.load_deck(d, row);
                d
            }
        };
        let g = djsugar_engine::deck_group(deck);
        let was = (s.ctl(&g, "rate"), s.ctl(&g, "rateRange"), s.ctl(&g, "keylock"));
        let rows = ed::kept(&path);
        let dropped = ed::dropped(&path, &rows);
        let status = match (&dropped, ed::edited(&path)) {
            (Some(f), _) => format!("{} is in the lyrics folder: FILES takes it in", f.display()),
            (None, true) => "Your own edit: words found online never replace it".into(),
            (None, false) if rows.is_empty() => "No words yet: EDIT adds lines, FILES imports a file".into(),
            _ => "Space or TAP stamps the pick at the playhead while it plays".into(),
        };
        Some(Self {
            path,
            title,
            doc: Doc::new(rows),
            pick: Pick::Line(0),
            by_word: false,
            looping: false,
            speed: 0,
            page: 0,
            deck,
            was,
            typing: None,
            text: String::new(),
            flags: Vec::new(),
            job: None,
            status,
            scroll: 0.0,
            list: Rect::default(),
            wave: Rect::default(),
            span: (0.0, 20.0),
            grab: None,
            dropped,
        })
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn holds(&self, s: &State) -> Option<u32> {
        let l = s.decks.get(self.deck)?.loaded.as_ref()?;
        (l.entry.path() == Some(&self.path)).then_some(l.rate.max(1))
    }

    fn secs(&self, s: &State) -> f64 {
        self.holds(s).map_or(0.0, |r| s.telemetry.decks[self.deck].position / f64::from(r))
    }

    fn length(&self, s: &State) -> f64 {
        let l = s.decks[self.deck].loaded.as_ref().filter(|_| self.holds(s).is_some());
        l.map_or(0.0, |l| l.frames as f64 / f64::from(l.rate.max(1)))
    }

    fn playing(&self, s: &State) -> bool {
        s.telemetry.decks[self.deck].playing
    }

    fn seek(&self, s: &mut State, at: f64) {
        let Some(rate) = self.holds(s) else { return };
        let frames = at.max(0.0) * f64::from(rate);
        s.send(Command::Seek(self.deck, frames));
        s.telemetry.decks[self.deck].position = frames;
    }

    fn play(&self, s: &mut State, on: bool) {
        if self.holds(s).is_some() {
            s.send(Command::Play(self.deck, on));
            s.telemetry.decks[self.deck].playing = on;
        }
    }

    /// Plays at `SPEEDS[n]` by the engine's time stretch, the pitch kept.
    fn set_speed(&mut self, s: &mut State, n: u8) {
        self.speed = n;
        let g = djsugar_engine::deck_group(self.deck);
        let speed = SPEEDS[usize::from(n) % SPEEDS.len()];
        if n == 0 {
            s.ctl_set(&g, "rateRange", self.was.1);
            s.ctl_set(&g, "rate", self.was.0);
            s.ctl_set(&g, "keylock", self.was.2);
            return;
        }
        let dir = if s.ctl(&g, "rate_dir") < 0.0 { -1.0 } else { 1.0 };
        s.ctl_set(&g, "keylock", 1.0);
        s.ctl_set(&g, "rateRange", 0.5);
        s.ctl_set(&g, "rate", (speed - 1.0) / (0.5 * dir));
    }

    /// Leaves: the deck plays as it did, and unsaved words are kept.
    pub fn close(mut self, s: &mut State) {
        self.end_typing(true);
        if self.speed != 0 {
            self.set_speed(s, 0);
        }
        self.play(s, false);
        if self.doc.changed {
            self.save(s);
        }
    }

    fn save(&mut self, s: &mut State) {
        let text = ed::save(&self.path, &self.doc.rows);
        self.doc.changed = false;
        let timed = self.doc.rows.iter().filter(|r| r.line.start.is_some()).count();
        crate::log::note(&format!(
            "lyrics editor: {} lines saved ({timed} timed, {} bytes), the decks and player show them",
            self.doc.rows.len(),
            text.len()
        ));
        s.relook_lyrics(&Arc::from(self.path.as_path()));
        self.status = "Saved as your own: the decks and the player show it now".into();
    }

    pub fn end_typing(&mut self, keep: bool) {
        if let Some(i) = self.typing.take()
            && keep
        {
            let text = std::mem::take(&mut self.text);
            self.doc.set_text(i, text.trim());
        }
    }

    fn start_typing(&mut self, s: &mut State, i: usize) {
        self.end_typing(true);
        let Some(r) = self.doc.rows.get(i) else { return };
        self.text = r.line.text.clone();
        self.typing = Some(i);
        s.caret = crate::edit::Caret::end(&self.text);
        s.keys_asked = true;
    }

    fn time_of(&self, p: Pick) -> Option<f64> {
        let l = &self.doc.rows.get(p.line())?.line;
        match p {
            Pick::Line(_) => l.start,
            Pick::Word(_, w) => l.words.get(w).map(|w| w.start),
        }
    }

    fn pick_line(&mut self, i: usize) {
        self.pick = if self.by_word { Pick::Word(i, 0) } else { Pick::Line(i) };
    }

    /// Space or TAP: playing, the pick is stamped where the song is and the next is picked; else it plays.
    fn tap(&mut self, s: &mut State) {
        if !self.playing(s) {
            return self.play(s, true);
        }
        if self.doc.rows.is_empty() {
            return;
        }
        let at = self.secs(s);
        self.doc.stamp(self.pick, at);
        if let Some(next) = self.doc.after(self.pick) {
            self.pick = next;
            self.show(self.pick.line());
        } else {
            self.status = "Every line stamped: play it through to hear them, or nudge".into();
        }
    }

    /// Scrolls the list so line `i` shows.
    fn show(&mut self, i: usize) {
        let y = i as f32 * GOOD;
        if y < self.scroll {
            self.scroll = y;
        } else if y + GOOD > self.scroll + self.list.h {
            self.scroll = y + GOOD - self.list.h;
        }
    }

    fn start(&mut self, what: &str, job: impl FnOnce(djsugar_engine::word_timing::Report) -> Done + Send + 'static) {
        if self.job.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let said = Arc::new(Mutex::new(what.to_owned()));
        let to = said.clone();
        let report: djsugar_engine::word_timing::Report = Arc::new(move |stage| {
            let djsugar_engine::word_timing::Stage::Listening(n) = stage;
            *to.lock().unwrap_or_else(|e| e.into_inner()) = format!("Listening {n}%");
        });
        let _ = std::thread::Builder::new().name("lyrics editor".into()).spawn(move || {
            djsugar_engine::background::lower_priority();
            let _ = tx.send(job(report));
        });
        self.job = Some((rx, said));
    }

    /// What came back from a job, taken in.
    fn poll(&mut self, s: &mut State) {
        let Some(done) = self.job.as_ref().and_then(|(rx, _)| rx.try_recv().ok()) else { return };
        self.job = None;
        match done {
            Done::Timed(Ok((lines, way))) => {
                self.doc.take_times(&lines);
                self.flags.clear();
                self.status = match way {
                    Way::Aligner => "Each word timed where the aligner hears it".into(),
                    Way::Voice => "Timed by line where the vocals sing: the aligner can't spell these words".into(),
                };
            }
            Done::Checked(Ok(flags)) => {
                self.status = match flags.len() {
                    0 => "Every line is where it is sung".into(),
                    n => format!("{n} lines off: FIX THESE, or OK each one"),
                };
                self.flags = flags;
            }
            Done::Chosen(Ok(Some(file))) => self.take_in(&file),
            Done::Chosen(Ok(None)) | Done::Saved(Ok(false)) => {}
            Done::Saved(Ok(true)) => self.status = "Written where you chose".into(),
            Done::Timed(Err(why)) | Done::Checked(Err(why)) | Done::Chosen(Err(why)) | Done::Saved(Err(why)) => {
                crate::log::note(&format!("lyrics editor: {why}"));
                self.status = format!("Could not: {why}");
            }
        }
        s.typed_rev += 1;
    }

    fn take_in(&mut self, file: &std::path::Path) {
        match ed::read_file(file) {
            Ok(rows) => {
                let n = rows.len();
                self.doc.keep_rows(rows);
                self.flags.clear();
                self.pick = Pick::Line(0);
                self.status = format!("{n} lines taken in from {}: SAVE keeps them", file.display());
            }
            Err(why) => self.status = why,
        }
    }

    fn export(&mut self, s: &mut State, f: Format) {
        let Some(file) = ed::export(&self.path, &self.doc.rows, f) else {
            self.status = "The lyrics folder can't be written".into();
            return;
        };
        self.status = format!("Written to {}", file.display());
        if s.choosing {
            return;
        }
        s.choosing = true;
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.start("Choosing where to write it", move |_| {
            Done::Saved(crate::choose::save_as(&file, &name, crate::choose::Kind::Lyrics))
        });
    }

    pub fn press(&mut self, s: &mut State, l: Lx) {
        if !matches!(l, Lx::Edit | Lx::Split | Lx::List) {
            self.end_typing(true);
        }
        let n = self.doc.rows.len();
        match l {
            Lx::Done => {}
            Lx::Play => {
                let on = !self.playing(s);
                self.play(s, on);
            }
            Lx::Tap => self.tap(s),
            Lx::Undo => {
                self.doc.undo();
            }
            Lx::Redo => {
                self.doc.redo();
            }
            Lx::Save => self.save(s),
            Lx::Page(k) => self.page = k,
            Lx::Wave => {
                let x = s.prepare.mix.tap.0;
                self.grab = self.edge_at(x);
                match self.grab {
                    Some(p) => {
                        self.pick = p;
                        self.doc.begin_move();
                    }
                    None => self.seek(s, self.at_x(x)),
                }
            }
            Lx::List => {}
            Lx::Row(i) => {
                if self.typing == Some(i) {
                    return;
                }
                self.end_typing(true);
                self.pick_line(i);
                if let Some(at) = self.time_of(Pick::Line(i)) {
                    self.seek(s, at);
                }
            }
            Lx::Word(i, w) => {
                self.pick = Pick::Word(i, usize::from(w));
                if let Some(at) = self.time_of(self.pick) {
                    self.seek(s, at);
                }
            }
            Lx::ByWord => {
                self.by_word = !self.by_word;
                self.pick_line(self.pick.line());
            }
            Lx::Loop => self.looping = !self.looping,
            Lx::Speed(k) => self.set_speed(s, k),
            Lx::Nudge(ms) => self.doc.nudge(self.pick, f64::from(ms) / 1000.0),
            Lx::All(ms) => self.doc.offset_all(f64::from(ms) / 1000.0),
            Lx::Edit => {
                if n == 0 {
                    let at = self.doc.add(0);
                    self.pick = Pick::Line(at);
                }
                self.start_typing(s, self.pick.line());
            }
            Lx::Add => {
                let at = self.doc.add(self.pick.line());
                self.pick = Pick::Line(at);
                self.show(at);
                self.start_typing(s, at);
            }
            Lx::Split => {
                let i = self.pick.line();
                let at = match self.typing {
                    Some(k) if k == i => s.caret.at,
                    _ => self.doc.rows.get(i).map_or(0, |r| r.line.text.chars().count() / 2),
                };
                self.end_typing(true);
                let text: Vec<char> = self.doc.rows.get(i).map(|r| r.line.text.chars().collect()).unwrap_or_default();
                // Cut at a space near the middle, not in a word.
                let at =
                    (0..text.len()).filter(|&k| text[k] == ' ').min_by_key(|&k| k.abs_diff(at)).map_or(at, |k| k + 1);
                self.doc.split(i, at);
            }
            Lx::Merge => self.doc.merge(self.pick.line()),
            Lx::Delete => {
                self.doc.delete(self.pick.line());
                self.pick = Pick::Line(self.pick.line().min(self.doc.rows.len().saturating_sub(1)));
            }
            Lx::Part => self.doc.next_part(self.pick.line()),
            Lx::TimeIt => {
                let (path, rows) = (self.path.clone(), self.doc.rows.clone());
                self.start("Timing the words", move |r| Done::Timed(ed::time_for_me(&path, &rows, r)));
            }
            Lx::Check => {
                let (path, rows) = (self.path.clone(), self.doc.rows.clone());
                self.start("Checking against the singing", move |r| Done::Checked(ed::check(&path, &rows, r)));
            }
            Lx::FixAll => {
                let flags = std::mem::take(&mut self.flags);
                self.doc.fix(&flags);
                self.status = format!("{} lines set where they are sung", flags.len());
            }
            Lx::Accept(k) => {
                if k < self.flags.len() {
                    let f = self.flags.remove(k);
                    self.doc.fix(std::slice::from_ref(&f));
                }
            }
            Lx::Import => {
                if s.choosing {
                    return;
                }
                let Some(dir) = ed::folder() else { return };
                s.choosing = true;
                self.start("Choosing a file", move |_| {
                    Done::Chosen(crate::choose::open(&dir, crate::choose::Kind::Lyrics))
                });
            }
            Lx::Dropped => {
                if let Some(f) = self.dropped.take() {
                    self.take_in(&f);
                }
            }
            Lx::Export(k) => self.export(s, Format::ALL[usize::from(k) % Format::ALL.len()]),
            Lx::Share => {
                let by_word = self.doc.rows.iter().any(|r| !r.line.words.is_empty());
                let text = ed::write(&self.doc.rows, if by_word { Format::Words } else { Format::Lrc });
                if !crate::open::send(&text) {
                    self.status = "Nothing here to share with".into();
                }
            }
        }
    }

    /// Seconds at `x` on the waveform.
    fn at_x(&self, x: f32) -> f64 {
        let w = f64::from(self.wave.w.max(1.0));
        self.span.0 + (self.span.1 - self.span.0) * f64::from(x - self.wave.x) / w
    }

    fn x_at(&self, t: f64) -> f32 {
        self.wave.x + ((t - self.span.0) / (self.span.1 - self.span.0).max(0.01)) as f32 * self.wave.w
    }

    /// The start drawn nearest `x`, near enough to take: a word of the picked line by word, else a line.
    fn edge_at(&self, x: f32) -> Option<Pick> {
        let mut best: Option<(f32, Pick)> = None;
        let mut near = |d: f32, p: Pick| {
            if d <= GRAB && best.is_none_or(|b| d < b.0) {
                best = Some((d, p));
            }
        };
        for (i, r) in self.doc.rows.iter().enumerate() {
            if self.by_word && i == self.pick.line() {
                for (w, word) in r.line.words.iter().enumerate() {
                    near((self.x_at(word.start) - x).abs(), Pick::Word(i, w));
                }
            } else if let Some(at) = r.line.start {
                near((self.x_at(at) - x).abs(), Pick::Line(i));
            }
        }
        best.map(|b| b.1)
    }

    pub fn drag(&mut self, l: Lx, x: f32, dy: f32) {
        match l {
            Lx::Wave => {
                if let Some(p) = self.grab {
                    self.doc.move_to(p, self.at_x(x));
                }
            }
            _ => self.scroll = (self.scroll - dy).max(0.0),
        }
    }

    pub fn wheel(&mut self, dy: f32) {
        self.scroll = (self.scroll - dy).max(0.0);
    }

    pub fn key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        let n = self.doc.rows.len();
        match key {
            Key::Space | Key::Char(' ') if m.shift => self.press(s, Lx::Play),
            Key::Space | Key::Char(' ') => self.tap(s),
            Key::Char('z') if m.ctrl && m.shift => self.press(s, Lx::Redo),
            Key::Char('z') if m.ctrl => self.press(s, Lx::Undo),
            Key::Char('y') if m.ctrl => self.press(s, Lx::Redo),
            Key::Char('s') if m.ctrl => self.press(s, Lx::Save),
            Key::Up if n > 0 => self.press(s, Lx::Row(self.pick.line().saturating_sub(1))),
            Key::Down if n > 0 => self.press(s, Lx::Row((self.pick.line() + 1).min(n - 1))),
            Key::Left | Key::Right => {
                let ms = if m.shift { 100 } else { 10 };
                self.press(s, Lx::Nudge(if key == Key::Left { -ms } else { ms }));
            }
            Key::Enter if n > 0 => self.press(s, Lx::Edit),
            _ => return false,
        }
        true
    }

    /// Each frame: what jobs sent taken in, the loop kept, the waveform following the song.
    fn tick(&mut self, s: &mut State) {
        self.poll(s);
        let now = self.secs(s);
        if self.looping
            && self.playing(s)
            && let (Some(a), Some(b)) = (self.time_of(Pick::Line(self.pick.line())), self.doc.end_of(self.pick.line()))
            && (now >= b || now < a - 0.5)
        {
            self.seek(s, a);
        }
        let width = (self.span.1 - self.span.0).max(1.0);
        let focus = if self.playing(s) || self.grab.is_some() { now } else { self.time_of(self.pick).unwrap_or(now) };
        if self.grab.is_none() && (focus < self.span.0 + width * 0.1 || focus > self.span.0 + width * 0.8) {
            self.span.0 = (focus - width * 0.25).max(0.0);
        }
        self.span.1 = self.span.0 + width;
    }

    fn button(p: &mut Painter, s: &mut State, f: &mut (f32, f32, Rect), label: &str, on: bool, l: Lx) {
        let w = (p.text_width(CAP, label) + 30.0).max(GOOD).min(f.2.w);
        if f.0 > f.2.x && f.0 + w > f.2.x + f.2.w {
            f.0 = f.2.x;
            f.1 += GOOD + 6.0;
        }
        chip(p, s, Rect::new(f.0, f.1, w, GOOD), label, on, t(l));
        f.0 += w + 6.0;
    }

    pub fn paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.tick(s);
        // The head: leave, play, tap; the song; undo, redo, save.
        let mut x = r.x;
        for (label, on, l) in [
            ("< DONE", false, Lx::Done),
            (if self.playing(s) { "PAUSE" } else { "PLAY" }, false, Lx::Play),
            ("TAP", true, Lx::Tap),
        ] {
            let w = (p.text_width(CAP, label) + 30.0).max(GOOD + 8.0);
            chip(p, s, Rect::new(x, r.y, w, GOOD), label, on, t(l));
            x += w + 6.0;
        }
        let right = [("SAVE", self.doc.changed, Lx::Save), ("REDO", false, Lx::Redo), ("UNDO", false, Lx::Undo)];
        let mut rx = r.x + r.w;
        for (label, on, l) in right {
            let w = (p.text_width(CAP, label) + 30.0).max(GOOD + 8.0);
            rx -= w;
            chip(p, s, Rect::new(rx, r.y, w, GOOD), label, on, t(l));
            rx -= 6.0;
        }
        let now = self.secs(s);
        p.text_in(x + 6.0, r.y + 20.0, rx - x - 12.0, TITLE, &self.title);
        let mark = if ed::edited(&self.path) || self.doc.changed { "  YOUR EDIT" } else { "" };
        let say = format!("{} / {}{mark}", stamp(Some(now)), stamp(Some(self.length(s))));
        p.text_in(x + 6.0, r.y + 40.0, rx - x - 12.0, NOTE, &say);
        let top = r.y + GOOD + 10.0;
        // Short screens, a phone on its side: the waveform and tools on the left, the lines on the right.
        let short = r.h < 560.0;
        let side = if short { Rect::new(r.x, top, r.w * 0.56, r.y + r.h - top) } else { Rect::new(r.x, top, r.w, r.h) };
        let mut y = top;
        let wh = if short { 84.0 } else { (r.h * 0.2).clamp(70.0, 150.0) };
        self.wave = Rect::new(side.x, y, side.w, wh);
        let width = if self.wave.w < 600.0 { 12.0 } else { 20.0 };
        self.span.1 = self.span.0 + width;
        self.paint_wave(p, s, now);
        y += wh + 8.0;
        // The pages of tools, then the open page's.
        let mut f = (side.x, y, side);
        for (k, name) in PAGES.iter().enumerate() {
            Self::button(p, s, &mut f, name, self.page == k as u8, Lx::Page(k as u8));
        }
        f.0 += 10.0;
        self.tools(p, s, &mut f);
        y = f.1 + GOOD + 6.0;
        let status = match &self.job {
            Some((_, said)) => said.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            None => self.status.clone(),
        };
        let ink = Style { colour: if self.job.is_some() { ACCENT } else { DIM }, ..NOTE };
        p.text_in(side.x, y + 12.0, side.w, ink, &status);
        y += 20.0;
        self.list = if short {
            let x = side.x + side.w + 10.0;
            Rect::new(x, top, r.x + r.w - x, r.y + r.h - top)
        } else {
            Rect::new(r.x, y, r.w, (r.y + r.h - y).max(GOOD))
        };
        self.paint_list(p, s);
    }

    fn tools(&mut self, p: &mut Painter, s: &mut State, f: &mut (f32, f32, Rect)) {
        let b = |p: &mut Painter, s: &mut State, f: &mut (f32, f32, Rect), label: &str, on: bool, l: Lx| {
            Self::button(p, s, f, label, on, l);
        };
        match self.page {
            0 => {
                b(p, s, f, if self.by_word { "BY WORD" } else { "BY LINE" }, self.by_word, Lx::ByWord);
                b(p, s, f, "LOOP LINE", self.looping, Lx::Loop);
                for (k, v) in SPEEDS.iter().enumerate() {
                    b(p, s, f, &format!("{v}x"), self.speed == k as u8, Lx::Speed(k as u8));
                }
                for ms in [-100, -10, 10, 100] {
                    b(p, s, f, &format!("{ms:+} MS"), false, Lx::Nudge(ms));
                }
                for ms in [-100, -10, 10, 100] {
                    b(p, s, f, &format!("ALL {ms:+}"), false, Lx::All(ms));
                }
            }
            1 => {
                let part = self.doc.rows.get(self.pick.line()).and_then(|r| r.part.clone());
                for (label, l) in [("EDIT WORDS", Lx::Edit), ("ADD LINE", Lx::Add), ("SPLIT", Lx::Split)] {
                    b(p, s, f, label, false, l);
                }
                for (label, l) in [("MERGE WITH NEXT", Lx::Merge), ("DELETE", Lx::Delete)] {
                    b(p, s, f, label, false, l);
                }
                let part = format!("PART: {}", part.as_deref().unwrap_or("NONE").to_uppercase());
                b(p, s, f, &part, false, Lx::Part);
            }
            2 => {
                b(p, s, f, "TIME IT FOR ME", true, Lx::TimeIt);
                b(p, s, f, "RE-CHECK", false, Lx::Check);
                if !self.flags.is_empty() {
                    b(p, s, f, &format!("FIX THESE ({})", self.flags.len()), true, Lx::FixAll);
                }
            }
            _ => {
                b(p, s, f, "IMPORT", false, Lx::Import);
                if self.dropped.is_some() {
                    b(p, s, f, "TAKE IN FROM THE FOLDER", true, Lx::Dropped);
                }
                for (k, fm) in Format::ALL.iter().enumerate() {
                    b(p, s, f, &format!("EXPORT {}", fm.name()), false, Lx::Export(k as u8));
                }
                if cfg!(target_os = "android") {
                    b(p, s, f, "SHARE", false, Lx::Share);
                }
            }
        }
    }

    fn paint_wave(&mut self, p: &mut Painter, s: &mut State, now: f64) {
        let w = self.wave;
        p.rect(w.x, w.y, w.w, w.h, 10.0, theme::WELL);
        let band = 18.0;
        let len = self.length(s).max(1.0);
        let (a, b) = self.span;
        if let Some(l) = s.decks[self.deck].loaded.as_ref().filter(|_| self.holds(s).is_some()) {
            if let Some(st) = &l.structure {
                for sec in &st.sections {
                    let (x0, x1) =
                        (self.x_at(st.first + sec.from as f64 * st.bar), self.x_at(st.first + sec.to as f64 * st.bar));
                    let (x0, x1) = (x0.max(w.x), x1.min(w.x + w.w));
                    if x1 - x0 < 2.0 {
                        continue;
                    }
                    p.rect(x0 + 1.0, w.y + 2.0, x1 - x0 - 2.0, band - 4.0, 4.0, fade(ACCENT, 0x40));
                    p.text_in(x0 + 5.0, w.y + 13.0, x1 - x0 - 8.0, CAP, sec.label.name());
                }
            }
            let n = l.overview.len();
            if n > 0 {
                let mid = w.y + band + (w.h - band) / 2.0;
                let cols = (w.w / 2.0) as usize;
                for c in 0..cols {
                    let at = a + (b - a) * c as f64 / cols as f64;
                    if !(0.0..len).contains(&at) {
                        continue;
                    }
                    let v = f32::from(l.overview[((at / len) * n as f64) as usize % n]) / 255.0;
                    let h = v * (w.h - band) * 0.45;
                    p.rect(w.x + c as f32 * 2.0, mid - h, 1.5, h * 2.0, 0.0, fade(TEXT, 0x50));
                }
            }
        }
        let flagged = |i: usize| self.flags.iter().any(|f| f.line == i);
        for (i, r) in self.doc.rows.iter().enumerate() {
            let Some(at) = r.line.start else { continue };
            let x = self.x_at(at);
            if x < w.x || x > w.x + w.w {
                continue;
            }
            let picked = self.pick.line() == i;
            let ink = if flagged(i) {
                WARN
            } else if picked {
                ACCENT
            } else {
                fade(TEXT, 0xa0)
            };
            p.line((x, w.y + band), (x, w.y + w.h), if picked { 2.5 } else { 1.5 }, ink);
            p.text_in(x + 3.0, w.y + band + 12.0, 60.0, Style { colour: ink, ..CAP }, &(i + 1).to_string());
            if self.by_word && picked {
                for (k, word) in r.line.words.iter().enumerate() {
                    let wx = self.x_at(word.start);
                    let on = self.pick == Pick::Word(i, k);
                    p.line(
                        (wx, w.y + w.h - 26.0),
                        (wx, w.y + w.h),
                        if on { 2.5 } else { 1.0 },
                        if on { ACCENT } else { DIM },
                    );
                    p.text_in(wx + 2.0, w.y + w.h - 6.0, 70.0, NOTE, word.text.trim());
                }
            }
        }
        let x = self.x_at(now);
        if x >= w.x && x <= w.x + w.w {
            p.line((x, w.y), (x, w.y + w.h), 2.0, rgb(0x40c4ff));
        }
        hit(s, w, Target::Prepare(t(Lx::Wave)));
    }

    fn paint_list(&mut self, p: &mut Painter, s: &mut State) {
        let r = self.list;
        hit(s, r, Target::Prepare(t(Lx::List)));
        let rows = self.doc.rows.len();
        if rows == 0 {
            p.text_in(r.x, r.y + 24.0, r.w, LINE, "No lines yet. EDIT, then ADD LINE, or import a file under FILES.");
            return;
        }
        self.scroll = self.scroll.min((rows as f32 * GOOD - r.h).max(0.0));
        let now = self.secs(s);
        let sung = djsugar_engine::lyrics::line_at(&self.doc.lines(), now);
        let first = (self.scroll / GOOD) as usize;
        for i in first..rows {
            let y = r.y + i as f32 * GOOD - self.scroll;
            if y + GOOD > r.y + r.h + 0.5 {
                break;
            }
            let row = &self.doc.rows[i];
            let b = Rect::new(r.x, y, r.w, GOOD - 4.0);
            let picked = self.pick.line() == i;
            let flag = self.flags.iter().position(|f| f.line == i);
            let fill = if picked {
                fade(ACCENT, 0x30)
            } else if sung == Some(i) {
                theme::RAISED
            } else {
                theme::PANEL
            };
            p.rect(b.x, b.y, b.w, b.h, 8.0, fill);
            if flag.is_some() {
                p.outlined(b.x, b.y, b.w, b.h, 8.0, 0, 1.0, WARN);
            }
            hit(s, b, Target::Prepare(t(Lx::Row(i))));
            p.text(
                b.x + 10.0,
                b.y + 27.0,
                Style { colour: if row.line.start.is_some() { DIM } else { WARN }, ..NOTE },
                &stamp(row.line.start),
            );
            let mut x = b.x + 84.0;
            if let Some(part) = &row.part {
                let pw = p.text_width(CAP, part) + 12.0;
                p.rect(x, b.y + 12.0, pw, 20.0, 10.0, fade(ACCENT, 0x40));
                p.text(x + 6.0, b.y + 26.0, Style { colour: TEXT, ..CAP }, part);
                x += pw + 8.0;
            }
            let mut right = b.x + b.w - 8.0;
            if let Some(k) = flag {
                let w = 64.0;
                chip(p, s, Rect::new(right - w, b.y, w, GOOD - 4.0), "OK", true, t(Lx::Accept(k)));
                right -= w + 8.0;
                let said = self.flags[k].said();
                let sw = p.text_width(NOTE, &said).min(right - x - 60.0).max(0.0);
                p.text_in(right - sw, b.y + 27.0, sw, Style { colour: WARN, ..NOTE }, &said);
                right -= sw + 8.0;
            }
            let room = (right - x).max(0.0);
            if self.typing == Some(i) {
                p.outlined(x - 4.0, b.y + 6.0, room, b.h - 12.0, 6.0, theme::WELL, 1.0, ACCENT);
                p.text_in(x, b.y + 27.0, room - 8.0, LINE, &format!("{}|", self.text));
            } else if picked && self.by_word && !row.line.text.is_empty() {
                let mut wx = x;
                for (k, word) in ed::pieces(&row.line.text).iter().enumerate() {
                    let label = word.trim();
                    let ww = (p.text_width(LINE, label) + 16.0).max(GOOD);
                    if wx + ww > x + room {
                        break;
                    }
                    let on = self.pick == Pick::Word(i, k);
                    let timed = row.line.words.len() > k;
                    let ink = if on {
                        ACCENT
                    } else if timed {
                        theme::BORDER
                    } else {
                        WARN
                    };
                    p.outlined(wx, b.y + 4.0, ww, b.h - 8.0, 8.0, theme::CONTROL, 1.0, ink);
                    theme::centred(p, Rect::new(wx, b.y + 4.0, ww, b.h - 8.0), LINE, label);
                    hit(s, Rect::new(wx, b.y, ww, b.h), Target::Prepare(t(Lx::Word(i, k as u16))));
                    wx += ww + 4.0;
                }
            } else {
                let text = if row.line.text.is_empty() { "(empty line)" } else { &row.line.text };
                p.text_in(x, b.y + 27.0, room, LINE, text);
            }
        }
    }
}

impl Prepare {
    pub(super) fn lyric_open(&mut self, s: &mut State, row: usize) {
        if let Some(old) = self.inbox.lyric.take() {
            old.close(s);
        }
        self.inbox.lyric = Lyric::open(s, row).map(Box::new);
    }

    pub(super) fn lyric_press(&mut self, s: &mut State, l: Lx) {
        let Some(mut e) = self.inbox.lyric.take() else { return };
        if l == Lx::Done {
            e.close(s);
            return;
        }
        e.press(s, l);
        self.inbox.lyric = Some(e);
    }

    pub(super) fn lyric_paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> bool {
        let Some(mut e) = self.inbox.lyric.take() else { return false };
        e.paint(p, s, r);
        self.inbox.lyric = Some(e);
        true
    }

    /// Whether the lyrics editor's words are being typed.
    pub(crate) fn lyric_typing(&self) -> bool {
        self.inbox.lyric.as_ref().is_some_and(|e| e.typing.is_some())
    }

    /// What Prepare's keys type into: a line of the lyrics editor, else the song search.
    pub(crate) fn typed_text(&mut self) -> &mut String {
        match &mut self.inbox.lyric {
            Some(e) if e.typing.is_some() => &mut e.text,
            _ => self.find.text_mut(),
        }
    }

    /// Whether the editor is waiting on the aligner or a file, so the screen keeps drawing.
    pub(crate) fn lyric_busy(&self) -> bool {
        self.inbox.lyric.as_ref().is_some_and(|e| e.busy())
    }

    pub(super) fn lyric_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        let Some(mut e) = self.inbox.lyric.take() else { return false };
        if e.typing.is_some() && matches!(key, Key::Enter | Key::Escape) {
            e.end_typing(key == Key::Enter);
            self.inbox.lyric = Some(e);
            return true;
        }
        if key == Key::Escape {
            e.close(s);
            return true;
        }
        let used = e.key(s, key, m);
        self.inbox.lyric = Some(e);
        used
    }

    pub(super) fn lyric_drag(&mut self, l: Lx, x: f32, dy: f32) {
        if let Some(e) = &mut self.inbox.lyric {
            e.drag(l, x, dy);
        }
    }

    pub(super) fn lyric_wheel(&mut self, dy: f32) -> bool {
        let Some(e) = &mut self.inbox.lyric else { return false };
        e.wheel(dy);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{frame, shoot, spot, state, tap};
    use super::super::{INBOX, Ib, Prep};
    use super::*;
    use crate::library;

    fn put_song(s: &mut State) -> usize {
        let dir = std::env::temp_dir().join(format!("djsugar-lyric-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Sung song.mp3");
        let text = "[re:DJ Sugar part 0|Verse]\n[00:01.00]<00:01.00>first <00:01.60>line of the song\n[00:04.20]second line comes in here\n[00:08.00]and a third\n[re:DJ Sugar part 3|Chorus]\n[00:11.50]la la la\n[00:14.00]the end\n";
        std::fs::write(path.with_extension("lrc"), text).unwrap();
        s.entries.push(library::file(path.clone(), "Sung song", "Someone", "Music"));
        let row = s.entries.len() - 1;
        let mut l = crate::state::Loaded::drawn(s.entries[row].clone(), 200, crate::lyrics::Lyrics::default());
        l.overview = (0..2000).map(|n| ((n * 37 % 160) + 40) as u8).collect();
        s.decks[0].loaded = Some(l);
        row
    }

    #[test]
    fn the_inbox_opens_the_editor_and_its_tools_work_by_finger() {
        for (w, h) in [(1366.0, 768.0), (2316.0 / 2.6, 1080.0 / 2.6)] {
            let (mut s, mut p) = state(3, w, h);
            let row = put_song(&mut s);
            tap(&mut s, &mut p, Prep::Section(INBOX), (w, h));
            tap(&mut s, &mut p, Prep::Inbox(Ib::Words), (w, h));
            tap(&mut s, &mut p, Prep::Inbox(Ib::Edit(row)), (w, h));
            tap(&mut s, &mut p, t(Lx::Row(1)), (w, h));
            tap(&mut s, &mut p, t(Lx::Nudge(100)), (w, h));
            let e = s.prepare.inbox.lyric.as_ref().expect("the editor is open");
            assert_eq!(e.doc.rows[1].line.start.map(|t| (t * 1000.0).round()), Some(4300.0), "nudged at {w}x{h}");
            assert_eq!(e.doc.rows[3].part.as_deref(), Some("Chorus"));
            for page in 0..PAGES.len() as u8 {
                tap(&mut s, &mut p, t(Lx::Page(page)), (w, h));
                for x in s.hits.iter().filter(|x| matches!(x.target, Target::Prepare(Prep::Inbox(Ib::Lyric(_))))) {
                    assert!(x.rect.h >= 43.5 || x.target == Target::Prepare(t(Lx::List)), "{:?} at {w}x{h}", x.target);
                }
            }
            let _ = spot(&s, t(Lx::Done));
            tap(&mut s, &mut p, t(Lx::Undo), (w, h));
            tap(&mut s, &mut p, t(Lx::Done), (w, h));
            assert!(s.prepare.inbox.lyric.is_none());
            frame(&mut s, &mut p, w, h);
        }
    }

    #[test]
    #[ignore = "writes pictures of the editor"]
    fn pictures_of_the_lyrics_editor() {
        let _ = std::fs::create_dir_all("/tmp/prep");
        let shapes = [
            ("desk", 1920.0, 1080.0, 1.0),
            ("laptop", 1366.0, 768.0, 1.0),
            ("side", 2316.0, 1080.0, 2.6),
            ("small", 1600.0, 720.0, 2.0),
        ];
        for (name, w, h, scale) in shapes {
            let size = (w / scale, h / scale);
            let (mut s, mut p) = state(3, size.0, size.1);
            let row = put_song(&mut s);
            tap(&mut s, &mut p, Prep::Section(INBOX), size);
            tap(&mut s, &mut p, Prep::Inbox(Ib::Words), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("lyrics-{name}-list"));
            tap(&mut s, &mut p, Prep::Inbox(Ib::Edit(row)), size);
            tap(&mut s, &mut p, t(Lx::Row(1)), size);
            s.telemetry.decks[0].position = 48_000.0 * 4.6;
            if let Some(e) = &mut s.prepare.inbox.lyric {
                let mut heard = e.doc.lines();
                heard[2].start = Some(8.6);
                e.flags = ed::recheck(&e.doc.rows, Some(&heard), &[]);
            }
            shoot(&mut s, &mut p, (w, h, scale), &format!("lyrics-{name}-time"));
            tap(&mut s, &mut p, t(Lx::ByWord), size);
            tap(&mut s, &mut p, t(Lx::Row(0)), size);
            tap(&mut s, &mut p, t(Lx::Page(2)), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("lyrics-{name}-auto"));
            tap(&mut s, &mut p, t(Lx::Page(1)), size);
            tap(&mut s, &mut p, t(Lx::Edit), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("lyrics-{name}-edit"));
            tap(&mut s, &mut p, t(Lx::Page(3)), size);
            shoot(&mut s, &mut p, (w, h, scale), &format!("lyrics-{name}-files"));
        }
    }
}
