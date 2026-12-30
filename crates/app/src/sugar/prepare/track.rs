//! Prepare's track editor: one song's waveform to zoom and pan, its map's sections under it (a tap plays that
//! section), hot cues A-H, memory cues, loops, intro and outro, grid, key, energy, tags, comment, lyrics, stems
//! and cues placed from the map in one tap, in a panel beside the waveform (Prepare is landscape only). The
//! whole song shows in a strip over the waveform; cue flags drag; a desk has keys for the lot.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use djsugar_engine::songmap::SongMap;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::look::{self, Tone};
use super::{Prep, Prepare, colour as part_colour, map};
use crate::prepare::autocue::{self, Planned};
use crate::prepare::notes::{self, Note};
use crate::state::{Key, Mods, State, Target};
use crate::store::Saved;
use crate::sugar::{CUES, fade, hit};
use crate::theme;

const TEXT: u32 = theme::TEXT;
const DIM: u32 = theme::DIM;
const ACCENT: u32 = theme::ACCENT;
const AMBER: u32 = rgb(0xffd54f);
const TITLE: Style = look::H1;
const BODY: Style = look::BODY;
const SOFT: Style = look::QUIET;
const LABEL: Style = Style::new(12.0, Weight::Bold, DIM);
/// Every control is at least this tall and wide.
const TOUCH: f32 = look::FINGER;
const GAP: f32 = look::GAP;
/// The whole song's strip over the waveform.
const OVERVIEW: f32 = 30.0;
/// Pad names, A to H.
const PADS: [&str; 8] = ["A", "B", "C", "D", "E", "F", "G", "H"];
/// How much a nudge moves the grid, in seconds.
const NUDGE: f64 = 0.010;
/// How many points the zoomable waveform is read at.
const DETAIL: usize = 4096;
/// The name window's fields: a hot cue's name (0-7), the comment, a new category, a new tag (TAG + category).
pub const COMMENT: u8 = 8;
pub const CATEGORY: u8 = 9;
pub const TAG: u8 = 16;

/// A tap in the track editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tk {
    Open,
    Close,
    Wave,
    /// The whole song's strip: the view goes where it is pressed, and follows a drag.
    Overview,
    /// A hot cue's flag on the waveform, by its pad: picked, and dragged along the beats.
    Cue(u8),
    Panel,
    /// A section of the map, by its place: heard, and the cursor put there.
    Part(u16),
    Hear,
    Zoom(i8),
    Pad(u8),
    Name,
    Colour,
    /// The picked pad becomes a loop of this many bars; 0 takes the loop off.
    Loop(u8),
    Clear,
    Auto,
    AutoKeep,
    AutoDrop,
    Nudge(i8),
    Half,
    Double,
    Tap,
    Lock,
    Catalogue,
    KeyStep(i8),
    KeyMode,
    KeyMeasured,
    Energy(u8),
    /// Stars, 1 to 5; the same again takes them off.
    Stars(u8),
    /// 0 the intro ends at the cursor, 1 the outro starts there, 2 and 3 clear them.
    Mark(u8),
    MemAdd,
    Mem(u8),
    MemDel(u8),
    /// A loop the map found, saved to the first free pad.
    MapLoop(u8),
    /// A library tag, by its place, put on or taken off.
    Tag(u16),
    /// A new tag in a category, by its place; one past the last is a free tag.
    TagNew(u8),
    CategoryNew,
    Comment,
    Lyrics,
    Stems,
    Write,
}

/// A section or cue being heard: on which deck, until when.
#[derive(Debug)]
pub(super) struct Heard {
    deck: usize,
    until: Instant,
    /// The song heard, so its row in the list shows it playing.
    pub(super) of: String,
}

/// What the files say of the song's lyrics and stems, looked at now and then rather than every frame.
#[derive(Debug, Default)]
struct Kept {
    at: Option<Instant>,
    lyrics: Option<bool>,
    lines: Vec<(f64, f64)>,
    stems: bool,
}

#[derive(Debug, Default)]
pub struct Editor {
    path: Option<String>,
    title: String,
    rate: u32,
    seconds: f64,
    wave: Arc<Mutex<Option<Vec<[u8; 4]>>>>,
    /// Zoom, 1 the whole song; and the second at the left edge.
    zoom: f32,
    from: f64,
    pub(super) cursor: f64,
    pick: Option<usize>,
    plan: Vec<Planned>,
    taps: Vec<Instant>,
    pub(super) heard: Option<Heard>,
    kept: Kept,
    scroll: f32,
    tall: f32,
    wave_r: Rect,
    over_r: Rect,
    /// A cue flag being dragged: its pad and where it is now, in seconds.
    moved: Option<(usize, f64)>,
    panel: Rect,
}

/// Where the editor's parts go: the waveform group, and the panel beside it.
pub fn layout(r: Rect) -> (Rect, Rect) {
    let w = (r.w * 0.42).clamp(360.0, 560.0).round();
    (Rect::new(r.x, r.y, r.w - w, r.h), Rect::new(r.x + r.w - w, r.y, w, r.h))
}

/// A length in minutes and seconds.
fn length(t: f64) -> String {
    let t = t.max(0.0).round() as u64;
    format!("{}:{:02}", t / 60, t % 60)
}

fn clock(t: f64) -> String {
    let t = t.max(0.0);
    format!("{}:{:04.1}", (t / 60.0).floor(), t % 60.0)
}

fn t(x: Tk) -> Target {
    Target::Prepare(Prep::Track(x))
}

fn button(p: &mut Painter, s: &mut State, r: Rect, label: &str, tone: Tone, x: Tk) {
    look::button(p, s, r, label, tone, Prep::Track(x));
}

/// A run of buttons touching, as one control: `lit` says which are lit.
fn segments(p: &mut Painter, s: &mut State, r: Rect, n: usize, lit: impl Fn(usize) -> bool, x: impl Fn(usize) -> Tk) {
    let w = r.w / n as f32;
    p.outlined(r.x, r.y, r.w, r.h, 10.0, fade(rgb(0xffffff), 0x0e), 1.0, fade(rgb(0xffffff), 0x1c));
    for k in 0..n {
        let b = Rect::new(r.x + k as f32 * w, r.y, w, r.h);
        if lit(k) {
            p.rect(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h - 4.0, 8.0, fade(ACCENT, 0x40));
        } else if s.pressed(t(x(k))) {
            p.rect(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h - 4.0, 8.0, fade(rgb(0xffffff), 0x20));
        }
        if k > 0 {
            p.rect(b.x, b.y + 10.0, 1.0, b.h - 20.0, 0.0, fade(rgb(0xffffff), 0x14));
        }
        hit(s, b, t(x(k)));
    }
}

/// Chips placed left to right, wrapping, each shown only if it fits whole between `top` and `foot`.
struct Flow {
    left: f32,
    right: f32,
    x: f32,
    y: f32,
    top: f32,
    foot: f32,
}

impl Flow {
    fn shown(&self, h: f32) -> bool {
        self.y >= self.top && self.y + h <= self.foot
    }

    fn chip(&mut self, p: &mut Painter, s: &mut State, label: &str, on: bool, x: Tk) {
        self.button(p, s, label, if on { Tone::On } else { Tone::Plain }, x);
    }

    fn button(&mut self, p: &mut Painter, s: &mut State, label: &str, tone: Tone, x: Tk) {
        let w = look::button_w(p, label).min((self.right - self.left).max(TOUCH));
        if self.x + w > self.right && self.x > self.left {
            self.line();
        }
        if self.shown(TOUCH) {
            button(p, s, Rect::new(self.x, self.y, w, TOUCH), label, tone, x);
        }
        self.x += w + GAP;
    }

    fn line(&mut self) {
        if self.x > self.left {
            self.y += TOUCH + GAP;
        }
        self.x = self.left;
    }

    fn label(&mut self, p: &mut Painter, text: &str) {
        self.line();
        self.y += look::LOOSE;
        if self.shown(18.0) {
            look::head(p, self.left, self.y, self.right - self.left, text);
        }
        self.y += 22.0;
    }

    fn say(&mut self, p: &mut Painter, st: Style, text: &str) {
        self.line();
        if self.shown(22.0) {
            p.text_in(self.left, self.y + 16.0, self.right - self.left, st, text);
        }
        self.y += 24.0;
    }
}

impl Editor {
    pub fn is_open(&self) -> bool {
        self.path.is_some()
    }

    pub fn moving(&self) -> bool {
        self.heard.is_some() || (self.is_open() && self.wave.lock().is_ok_and(|w| w.is_none()))
    }

    /// The open song's key in the prep notes.
    fn key(&self) -> &str {
        self.path.as_deref().unwrap_or_default()
    }

    fn open(&mut self, path: &str, title: &str, seconds: f64) {
        let p = Path::new(path);
        self.path = Some(path.to_string());
        self.title = title.to_string();
        self.rate = sugar_decode::rate(p).unwrap_or(44_100);
        self.seconds = seconds.max(1.0);
        self.zoom = 1.0;
        self.from = 0.0;
        self.cursor = 0.0;
        self.pick = None;
        self.moved = None;
        self.plan.clear();
        self.scroll = 0.0;
        self.kept = Kept::default();
        let wave = Arc::new(Mutex::new(None));
        self.wave = wave.clone();
        let owned = p.to_path_buf();
        // The waveform kept by the analysis, read finer than the library's; empty when not analysed yet.
        let read = move || {
            let w = djsugar_engine::cache::load(&owned).map(|a| a.waveform.overview(DETAIL)).unwrap_or_default();
            *wave.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(w);
        };
        if cfg!(test) {
            read();
        } else {
            std::thread::spawn(read);
        }
    }

    /// The seconds the waveform shows, from its left edge.
    fn span(&self) -> f64 {
        self.seconds / f64::from(self.zoom.max(1.0))
    }

    fn x_of(&self, sec: f64) -> f32 {
        let r = self.wave_r;
        r.x + ((sec - self.from) / self.span()) as f32 * r.w
    }

    fn sec_of(&self, x: f32) -> f64 {
        let r = self.wave_r;
        (self.from + f64::from((x - r.x) / r.w.max(1.0)) * self.span()).clamp(0.0, self.seconds)
    }

    fn zoom_by(&mut self, by: f32, around: f64) {
        let keep = (around - self.from) / self.span();
        self.zoom = (self.zoom * by).clamp(1.0, 64.0);
        self.from = (around - keep * self.span()).clamp(0.0, (self.seconds - self.span()).max(0.0));
    }

    fn look(&mut self) {
        if self.kept.at.is_some_and(|t| crate::clock::elapsed(t) < Duration::from_secs(2)) {
            return;
        }
        let Some(path) = self.path.clone() else { return };
        let p = Path::new(&path);
        self.kept.at = Some(crate::clock::now());
        self.kept.stems = djsugar_engine::stems::find(p).is_some();
        let text = std::fs::read_to_string(p.with_extension("lrc")).ok();
        let lyrics = text.as_deref().map(crate::lyrics::Lyrics::parse);
        self.kept.lines = lyrics.as_ref().map_or_else(Vec::new, |l| {
            let starts: Vec<f64> = l.lines.iter().filter_map(|x| x.start).collect();
            l.lines
                .iter()
                .filter(|x| !x.text.trim().is_empty())
                .filter_map(|x| {
                    let a = x.start?;
                    let next = starts.iter().copied().find(|&b| b > a).unwrap_or(a + 4.0);
                    Some((a, x.end.unwrap_or(next).min(next)))
                })
                .collect()
        });
        self.kept.lyrics = lyrics.map(|l| !l.lines.is_empty() && !l.untimed());
    }
}

/// The song's saved marks, the grid filled in from its analysis or its map when it has none of its own.
fn saved(s: &State, path: &str, m: Option<&SongMap>, rate: u32) -> Saved {
    let mut sv = s.store.get(path).unwrap_or_default();
    if sv.grid.is_none() {
        sv.grid = djsugar_engine::cache::head(Path::new(path))
            .map(|(a, _)| (a.bpm, a.first_beat * f64::from(rate)))
            .filter(|g| g.0 > 0.0)
            .or_else(|| m.filter(|m| m.bpm > 0.0).map(|m| (f64::from(m.bpm), m.downbeat * f64::from(rate))));
    }
    sv
}

/// Keeps `sv` for `path`, and on any deck that holds the song so it plays with the change.
fn keep(s: &mut State, path: &str, sv: Saved) {
    s.store.put(path, sv);
    for d in &mut s.decks {
        if d.loaded.as_ref().and_then(|l| l.entry.path()).is_some_and(|p| p.to_string_lossy() == path) {
            d.cues = sv.cues;
            d.cue_ends = sv.ends;
            d.cue_colours = sv.colours;
            d.grid_locked = sv.locked;
            if let Some(l) = &mut d.loaded {
                l.grid = sv.grid.map(|(bpm, first_beat)| sugar_analysis::Grid { bpm, first_beat }).or(l.grid);
                l.key = sv.key.or(l.key);
            }
        }
    }
}

/// Writes the comment, key and tempo into the file's tags, off the screen's thread; only when the DJ asked.
fn write_tags(path: &str, note: &Note, sv: &Saved) {
    if !note.write || cfg!(test) {
        return;
    }
    let (path, comment) = (std::path::PathBuf::from(path), note.comment.clone());
    let (key, bpm) = (sv.key.map(sugar_analysis::Key::name), sv.grid.map(|g| g.0));
    std::thread::spawn(move || {
        let Some(mut f) = djsugar_engine::tags::read(&path) else { return };
        f.comment = comment;
        if let Some(k) = key {
            f.key = k;
        }
        if let Some(b) = bpm {
            f.bpm = (b * 100.0).round() / 100.0;
        }
        if let Err(e) = djsugar_engine::tags::write(&path, &f) {
            crate::log::note(&format!("Prepare track tags not written to {}: {e}", path.display()));
        }
    });
}

/// Plays `from..to` of the song on a free deck; says why not when every deck is busy.
fn hear(s: &mut State, ed: &mut Editor, from: f64, to: f64) {
    let Some(path) = ed.path.clone() else { return };
    if let Some(h) = ed.heard.take() {
        s.stop_preview(h.deck);
    }
    match s.audition(Path::new(&path), &ed.title, Some(from), false) {
        Some(deck) => {
            let long = Duration::from_secs_f64((to - from).clamp(2.0, 60.0) + 1.5);
            ed.heard = Some(Heard { deck, until: Instant::now() + long, of: path.clone() });
            crate::log::note(&format!(
                "Prepare track heard {:.1}-{:.1} s of {} on deck {}",
                from,
                to,
                ed.title,
                deck + 1
            ));
        }
        None => {
            s.toast = Some(("A song is playing: the preview would be heard by the room".into(), crate::clock::now()));
        }
    }
}

impl State {
    /// What the name window typed for the track editor's `field`.
    pub(crate) fn track_typed(&mut self, field: u8, text: &str) {
        self.with_prepare(|pr, s| pr.track_typed_in(s, field, text));
    }
}

impl Prepare {
    fn track_typed_in(&mut self, s: &mut State, field: u8, text: &str) {
        let (ed, book) = (&mut self.track, &mut self.find.marks);
        let Some(path) = ed.path.clone() else { return };
        let text = text.trim();
        match field {
            0..8 => book.set_note(ed.key(), |n| n.names[usize::from(field)] = text.to_string()),
            COMMENT => {
                book.set_note(ed.key(), |n| n.comment = text.to_string());
                let m = map::get(Path::new(&path));
                write_tags(&path, &book.note(ed.key()), &saved(s, &path, m.as_deref(), ed.rate));
            }
            CATEGORY => {
                if !book.notes().add_category(text) && !text.is_empty() {
                    s.toast = Some(("That category is there already, or has a colon".into(), crate::clock::now()));
                }
            }
            f if f >= TAG && !text.is_empty() => {
                let cat = book.notes().cats.get(usize::from(f - TAG)).cloned();
                let name = cat.map_or_else(|| text.to_string(), |c| format!("{c}: {text}"));
                match s.tags.iter().position(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                    Some(i) if !s.tags[i].1.contains(&path) => s.tags[i].1.push(path),
                    Some(_) => {}
                    None => s.tags.push((name, vec![path])),
                }
                crate::store::save_tags(&s.tags);
            }
            _ => {}
        }
    }

    fn ask_name(s: &mut State, field: u8, now: &str) {
        s.name_buf = now.to_string();
        s.caret = crate::edit::Caret::end(now);
        s.naming = Some(crate::state::Shelf::Recordings);
        s.naming_track = Some(field);
    }

    /// The song picked in the list, opened in the editor.
    fn track_open(&mut self, s: &State) {
        let Some(path) = self.picked.clone() else { return };
        let title = self.picked_entry(s).map(|i| s.entries[i].title.to_string()).unwrap_or_default();
        let secs = map::get(Path::new(&path))
            .map(|m| m.duration)
            .or_else(|| sugar_decode::seconds(Path::new(&path)))
            .unwrap_or(180.0);
        self.track.open(&path, &title, secs);
        self.sheet = false;
        crate::log::note(&format!("Prepare track editor opened {title}"));
    }

    pub(super) fn track_press(&mut self, s: &mut State, x: Tk) {
        if x == Tk::Open {
            return self.track_open(s);
        }
        let (tx, _) = self.mix.tap;
        let (ed, book) = (&mut self.track, &mut self.find.marks);
        let Some(path) = ed.path.clone() else { return };
        let m = map::get(Path::new(&path));
        let mut sv = saved(s, &path, m.as_deref(), ed.rate);
        let rate = f64::from(ed.rate.max(1));
        let bar = sv.grid.map_or(2.0, |g| 240.0 / g.0.max(1.0));
        let (grid, frames) = (sv.grid, ed.rate);
        let snap = |t: f64| {
            let g = grid.map(|(bpm, first_beat)| sugar_analysis::Grid { bpm, first_beat });
            g.map_or(t, |g| g.snap(frames, t * rate) / rate).max(0.0)
        };
        let before = sv;
        match x {
            Tk::Open | Tk::Panel => {}
            Tk::Close => {
                if let Some(h) = ed.heard.take() {
                    s.stop_preview(h.deck);
                }
                ed.path = None;
            }
            Tk::Wave => {
                ed.cursor = snap(ed.sec_of(tx));
            }
            Tk::Overview => {
                let o = ed.over_r;
                let at = f64::from(((tx - o.x) / o.w.max(1.0)).clamp(0.0, 1.0)) * ed.seconds;
                ed.cursor = snap(at);
                ed.from = (at - ed.span() * 0.5).clamp(0.0, (ed.seconds - ed.span()).max(0.0));
            }
            Tk::Cue(k) => {
                let k = usize::from(k.min(7));
                if let Some(at) = sv.cues[k] {
                    ed.pick = Some(k);
                    ed.cursor = at / rate;
                    ed.moved = Some((k, at / rate));
                }
            }
            Tk::Part(n) => {
                if let Some(sec) = m.as_ref().and_then(|m| m.sections.get(usize::from(n))) {
                    let (a, b) = (sec.start, sec.end);
                    ed.cursor = a;
                    hear(s, ed, a, b);
                }
            }
            Tk::Hear => match ed.heard.take() {
                Some(h) => s.stop_preview(h.deck),
                None => {
                    let a = ed.cursor;
                    hear(s, ed, a, a + bar * 8.0);
                }
            },
            Tk::Zoom(d) => {
                let c = ed.cursor;
                ed.zoom_by(if d > 0 { 2.0 } else { 0.5 }, c);
            }
            Tk::Pad(n) => {
                let p = usize::from(n.min(7));
                match sv.cues[p] {
                    Some(at) if ed.pick == Some(p) => {
                        ed.cursor = at / rate;
                        let a = ed.cursor;
                        let b = sv.ends[p].map_or(a + bar * 8.0, |e| e / rate);
                        hear(s, ed, a, b);
                    }
                    Some(at) => {
                        ed.pick = Some(p);
                        ed.cursor = at / rate;
                    }
                    None => {
                        sv.cues[p] = Some((ed.cursor * rate).round());
                        sv.ends[p] = None;
                        sv.colours[p] = p as u8;
                        ed.pick = Some(p);
                    }
                }
            }
            Tk::Name => {
                if let Some(p) = ed.pick {
                    let now = book.note(ed.key()).names[p].clone();
                    Self::ask_name(s, p as u8, &now);
                }
            }
            Tk::Colour => {
                if let Some(p) = ed.pick {
                    sv.colours[p] = (sv.colours[p] + 1) % 8;
                }
            }
            Tk::Loop(bars) => {
                if let Some(p) = ed.pick.filter(|&p| sv.cues[p].is_some()) {
                    sv.ends[p] = (bars > 0).then(|| sv.cues[p].unwrap_or(0.0) + (f64::from(bars) * bar * rate).round());
                }
            }
            Tk::Clear => {
                if let Some(p) = ed.pick.take() {
                    sv.cues[p] = None;
                    sv.ends[p] = None;
                    book.set_note(ed.key(), |n| n.names[p].clear());
                }
            }
            Tk::Auto => {
                ed.look();
                ed.plan = m.as_ref().map_or_else(Vec::new, |m| autocue::plan(m, &ed.kept.lines, &sv.cues));
                let say = match (&m, ed.plan.len()) {
                    (None, _) => "The song is not mapped yet: map it first".to_string(),
                    (_, 0) => "No free pad, or nothing in the map to cue".to_string(),
                    (_, n) => format!("{n} cues from the map, shown dashed: keep them or drop them"),
                };
                s.toast = Some((say, crate::clock::now()));
            }
            Tk::AutoKeep => {
                let plan = std::mem::take(&mut ed.plan);
                for c in &plan {
                    sv.cues[c.slot] = Some((c.at * rate).round());
                    sv.ends[c.slot] = None;
                    sv.colours[c.slot] = c.colour;
                }
                let first = m.as_ref().and_then(|m| m.sections.first().copied());
                let last = m.as_ref().and_then(|m| m.sections.last().copied());
                let kind = djsugar_engine::phrases::PhraseKind::Intro;
                book.set_note(ed.key(), |n| {
                    for c in &plan {
                        n.names[c.slot].clone_from(&c.name);
                    }
                    n.intro = n.intro.or(first.filter(|f| f.kind == kind).map(|f| (f.start, f.end)));
                    let outro = djsugar_engine::phrases::PhraseKind::Outro;
                    n.outro = n.outro.or(last.filter(|f| f.kind == outro).map(|f| (f.start, f.end)));
                });
                crate::log::note(&format!("Prepare track auto-cue kept {} cues on {}", plan.len(), ed.title));
            }
            Tk::AutoDrop => ed.plan.clear(),
            Tk::Nudge(d) => {
                if let Some(g) = &mut sv.grid {
                    g.1 += f64::from(d) * NUDGE * rate;
                }
            }
            Tk::Half | Tk::Double => {
                if let Some(g) = &mut sv.grid {
                    g.0 *= if x == Tk::Half { 0.5 } else { 2.0 };
                }
            }
            Tk::Tap => {
                let now = Instant::now();
                ed.taps.retain(|&a| now.duration_since(a) < Duration::from_secs(2));
                if ed.taps.last().is_some_and(|&a| now.duration_since(a) > Duration::from_millis(1500)) {
                    ed.taps.clear();
                }
                ed.taps.push(now);
                if let [a, .., b] = ed.taps[..]
                    && ed.taps.len() >= 4
                {
                    let beat = b.duration_since(a).as_secs_f64() / (ed.taps.len() - 1) as f64;
                    let bpm = (60.0 / beat * 10.0).round() / 10.0;
                    let first = sv.grid.map_or(ed.cursor * rate, |g| g.1);
                    sv.grid = Some((bpm, first));
                }
            }
            Tk::Lock => sv.locked = !sv.locked,
            Tk::Catalogue => {
                let cat = crate::flow::perceive::profile(s, &path).and_then(|p| p.meta.as_ref()).map_or(0.0, |m| m.bpm);
                if let Some(g) = &mut sv.grid
                    && cat > 0.0
                {
                    g.0 = crate::flow::perceive::reconciled(g.0, false, cat);
                }
            }
            Tk::KeyStep(d) => {
                let k = sv.key.or_else(|| {
                    m.as_ref().and_then(|m| m.key).map(|k| sugar_analysis::Key { tonic: k.tonic, minor: k.minor })
                });
                let k = k.unwrap_or(sugar_analysis::Key { tonic: 0, minor: true });
                sv.key = Some(sugar_analysis::Key {
                    tonic: ((i16::from(k.tonic) + i16::from(d)).rem_euclid(12)) as u8,
                    ..k
                });
            }
            Tk::KeyMode => {
                let k = sv.key.or_else(|| {
                    m.as_ref().and_then(|m| m.key).map(|k| sugar_analysis::Key { tonic: k.tonic, minor: k.minor })
                });
                // The relative key: the same notes, the other mode.
                sv.key = k.map(|k| sugar_analysis::Key {
                    tonic: if k.minor { (k.tonic + 3) % 12 } else { (k.tonic + 9) % 12 },
                    minor: !k.minor,
                });
            }
            Tk::KeyMeasured => sv.key = None,
            Tk::Energy(e) => book.set_note(ed.key(), |n| {
                n.mark.energy = if n.mark.energy == Some(e) { None } else { Some(e.clamp(1, 10)) }
            }),
            Tk::Stars(n) => book.set_note(ed.key(), |x| {
                x.mark.rating = if x.mark.rating == Some(n) { None } else { Some(n.clamp(1, 5)) }
            }),
            Tk::Mark(k) => {
                let (c, end) = (ed.cursor, ed.seconds);
                book.set_note(ed.key(), |n| match k {
                    0 => n.intro = (c > 0.0).then_some((0.0, c)),
                    1 => n.outro = (c < end).then_some((c, end)),
                    2 => n.intro = None,
                    _ => n.outro = None,
                });
            }
            Tk::MemAdd => {
                let c = ed.cursor;
                book.set_note(ed.key(), |n| {
                    if !n.memory.iter().any(|&m| (m - c).abs() < 0.05) {
                        n.memory.push(c);
                        n.memory.sort_by(f64::total_cmp);
                    }
                });
            }
            Tk::Mem(i) => {
                if let Some(&at) = book.note(ed.key()).memory.get(usize::from(i)) {
                    ed.cursor = at;
                }
            }
            Tk::MemDel(i) => book.set_note(ed.key(), |n| {
                if usize::from(i) < n.memory.len() {
                    n.memory.remove(usize::from(i));
                }
            }),
            Tk::MapLoop(i) => {
                let l = m.as_ref().and_then(|m| Some((*m.loops.get(usize::from(i))?, m.bars.clone())));
                match (l, sv.cues.iter().position(Option::is_none)) {
                    (Some((l, bars)), Some(p)) => {
                        let at = bars.get(l.bar as usize).map_or(0.0, |b| b.start);
                        let end = bars.get((l.bar + l.bars) as usize).map_or(at + f64::from(l.bars) * bar, |b| b.start);
                        sv.cues[p] = Some((at * rate).round());
                        sv.ends[p] = Some((end * rate).round());
                        sv.colours[p] = 6;
                        ed.pick = Some(p);
                        ed.cursor = at;
                    }
                    (Some(_), None) => {
                        s.toast = Some(("Every pad is set: clear one first".into(), crate::clock::now()))
                    }
                    _ => {}
                }
            }
            Tk::Tag(i) => {
                if let Some((_, songs)) = s.tags.get_mut(usize::from(i)) {
                    match songs.iter().position(|k| *k == path) {
                        Some(k) => {
                            songs.remove(k);
                        }
                        None => songs.push(path.clone()),
                    }
                    crate::store::save_tags(&s.tags);
                }
            }
            Tk::TagNew(c) => Self::ask_name(s, TAG + c, ""),
            Tk::CategoryNew => Self::ask_name(s, CATEGORY, ""),
            Tk::Comment => {
                let now = book.note(ed.key()).comment;
                Self::ask_name(s, COMMENT, &now);
            }
            Tk::Lyrics => {
                let e = self.picked_entry(s).map(|i| (s.entries[i].artist.to_string(), s.entries[i].title.to_string()));
                let ed = &mut self.track;
                let (artist, title) = e.unwrap_or_else(|| (String::new(), ed.title.clone()));
                let (owned, secs) = (std::path::PathBuf::from(&path), ed.seconds);
                ed.kept.at = None;
                if !cfg!(test) {
                    std::thread::spawn(move || {
                        let l = crate::lyrics::find(&owned, &artist, &title, secs, true);
                        crate::log::note(&format!("Prepare track lyrics looked for: {} lines", l.lines.len()));
                    });
                }
                s.toast = Some(("Looking for the lyrics".into(), crate::clock::now()));
            }
            Tk::Stems => {
                let ed = &mut self.track;
                ed.kept.at = None;
                let say = match s.audition(Path::new(&path), &ed.title, None, true) {
                    Some(d) => format!("Making the stems on deck {}", d + 1),
                    None => "A song is playing: the stems are made once a deck is free".into(),
                };
                s.toast = Some((say, crate::clock::now()));
            }
            Tk::Write => {
                book.set_note(ed.key(), |n| n.write = !n.write);
                let n = book.note(ed.key());
                write_tags(&path, &n, &sv);
            }
        }
        if sv != before {
            keep(s, &path, sv);
            let n = self.find.marks.note(self.track.key());
            if sv.key != before.key || sv.grid != before.grid {
                write_tags(&path, &n, &sv);
            }
        }
    }

    /// A section of the picked song's map tapped in the list's sheet: heard there, the editor left shut.
    pub(super) fn track_part(&mut self, s: &mut State, n: u16) {
        let Some(path) = self.picked.clone() else { return };
        let Some(m) = map::get(Path::new(&path)) else { return };
        let Some(sec) = m.sections.get(usize::from(n)).copied() else { return };
        let title = self.picked_entry(s).map(|i| s.entries[i].title.to_string()).unwrap_or_default();
        let ed = &mut self.track;
        let open = ed.path.replace(path);
        let was = std::mem::replace(&mut ed.title, title);
        hear(s, ed, sec.start, sec.end);
        ed.path = open;
        ed.title = was;
    }

    /// A song of the list heard at its loudest part for a few bars, or from a third in when it is not mapped;
    /// pressed again on the song heard, the preview stops.
    pub(super) fn preview(&mut self, s: &mut State, path: String, title: String) {
        let ed = &mut self.track;
        if let Some(h) = ed.heard.take() {
            s.stop_preview(h.deck);
            if h.of == path {
                return;
            }
        }
        let (from, to) = match map::get(Path::new(&path)) {
            Some(m) => m
                .sections
                .iter()
                .max_by_key(|x| x.energy)
                .map_or((m.duration / 3.0, m.duration / 3.0 + 20.0), |x| (x.start, x.end.min(x.start + 30.0))),
            None => (60.0, 80.0),
        };
        let open = ed.path.replace(path);
        let was = std::mem::replace(&mut ed.title, title);
        hear(s, ed, from, to);
        ed.path = open;
        ed.title = was;
    }

    /// Stops a preview whose time is up, or whose deck was stopped by hand.
    pub(super) fn track_tick(&mut self, s: &mut State) {
        let ed = &mut self.track;
        if let Some(h) = &ed.heard
            && (Instant::now() >= h.until || (!s.telemetry.decks[h.deck].playing && s.prep_load.is_none()))
        {
            let d = h.deck;
            ed.heard = None;
            s.stop_preview(d);
        }
    }

    pub(super) fn track_drag(&mut self, x: Tk, dx: f32, dy: f32) {
        let ed = &mut self.track;
        match x {
            Tk::Wave => {
                let by = f64::from(dx / ed.wave_r.w.max(1.0)) * ed.span();
                ed.from = (ed.from - by).clamp(0.0, (ed.seconds - ed.span()).max(0.0));
            }
            Tk::Overview => {
                let by = f64::from(dx / ed.over_r.w.max(1.0)) * ed.seconds;
                ed.from = (ed.from + by).clamp(0.0, (ed.seconds - ed.span()).max(0.0));
            }
            Tk::Cue(_) => {
                let by = f64::from(dx / ed.wave_r.w.max(1.0)) * ed.span();
                let end = ed.seconds;
                if let Some((_, at)) = &mut ed.moved {
                    *at = (*at + by).clamp(0.0, end);
                }
            }
            _ => ed.scroll = (ed.scroll - dy).clamp(0.0, (ed.tall - ed.panel.h).max(0.0)),
        }
    }

    /// A cue flag let go: the cue moves to the beat nearest where it was dropped, its loop going with it.
    pub(super) fn track_release(&mut self, s: &mut State) -> bool {
        let Some((k, at)) = self.track.moved.take() else { return false };
        let Some(path) = self.track.path.clone() else { return true };
        let m = map::get(Path::new(&path));
        let mut sv = saved(s, &path, m.as_deref(), self.track.rate);
        let rate = f64::from(self.track.rate.max(1));
        let g = sv.grid.map(|(bpm, first_beat)| sugar_analysis::Grid { bpm, first_beat });
        let to = g.map_or(at * rate, |g| g.snap(self.track.rate, at * rate)).max(0.0).round();
        if let Some(was) = sv.cues[k].filter(|&w| (w - to).abs() >= 1.0) {
            sv.cues[k] = Some(to);
            sv.ends[k] = sv.ends[k].map(|e| e - was + to);
            self.track.cursor = to / rate;
            keep(s, &path, sv);
        }
        true
    }

    /// The editor's keys: Space hears, 1 to 8 a pad, arrows a beat (with Shift a bar), + and - zoom, T taps,
    /// [ and ] nudge the grid, L confirms it, M a memory cue, I and O the intro's end and the outro's start,
    /// Delete clears the picked pad.
    pub(super) fn track_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        if m.ctrl || m.alt || s.naming_track.is_some() {
            return false;
        }
        let x = match key {
            Key::Space => Tk::Hear,
            Key::Char(c @ '1'..='8') => Tk::Pad(c as u8 - b'1'),
            Key::Char('=' | '+') => Tk::Zoom(1),
            Key::Char('-') => Tk::Zoom(-1),
            Key::Char('t') => Tk::Tap,
            Key::Char('[') => Tk::Nudge(-1),
            Key::Char(']') => Tk::Nudge(1),
            Key::Char('l') => Tk::Lock,
            Key::Char('m') => Tk::MemAdd,
            Key::Char('i') => Tk::Mark(0),
            Key::Char('o') => Tk::Mark(1),
            Key::Char('h') => Tk::Half,
            Key::Char('d') => Tk::Double,
            Key::Delete | Key::Backspace => Tk::Clear,
            Key::Left | Key::Right => {
                let ed = &mut self.track;
                let Some(path) = ed.path.clone() else { return false };
                let sv = saved(s, &path, map::get(Path::new(&path)).as_deref(), ed.rate);
                let beat = sv.grid.map_or(0.5, |g| 60.0 / g.0.max(1.0)) * if m.shift { 4.0 } else { 1.0 };
                let d = if key == Key::Left { -beat } else { beat };
                ed.cursor = (ed.cursor + d).clamp(0.0, ed.seconds);
                if ed.x_of(ed.cursor) < ed.wave_r.x || ed.x_of(ed.cursor) > ed.wave_r.x + ed.wave_r.w {
                    ed.from = (ed.cursor - ed.span() * 0.5).clamp(0.0, (ed.seconds - ed.span()).max(0.0));
                }
                return true;
            }
            _ => return false,
        };
        self.track_press(s, x);
        true
    }

    pub(super) fn track_wheel(&mut self, x: f32, y: f32, dy: f32, ctrl: bool) -> bool {
        let ed = &mut self.track;
        if ed.wave_r.hit(x, y) {
            if ctrl || dy.abs() > 0.0 {
                let at = ed.sec_of(x);
                ed.zoom_by(if dy > 0.0 { 1.25 } else { 0.8 }, at);
            }
            return true;
        }
        if ed.panel.hit(x, y) {
            ed.scroll = (ed.scroll - dy).clamp(0.0, (ed.tall - ed.panel.h).max(0.0));
            return true;
        }
        false
    }

    pub(super) fn track_paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(path) = self.track.path.clone() else { return };
        let m = map::get(Path::new(&path));
        let sv = saved(s, &path, m.as_deref(), self.track.rate);
        let touch = self.desk.touch;
        let (ed, book) = (&mut self.track, &mut self.find.marks);
        ed.look();
        p.rect(r.x, r.y, r.w, r.h, 0.0, theme::BACKDROP);
        let (left, panel) = layout(r);
        hit(s, left, t(Tk::Panel));
        // Head: the song's name, its tempo, key and length, and a way back to the list.
        let close = Rect::new(left.x + left.w - 12.0 - look::button_w(p, "DONE"), left.y + 6.0, 0.0, TOUCH);
        let close = Rect { w: left.x + left.w - 12.0 - close.x, ..close };
        p.text_in(left.x + 12.0, left.y + 26.0, close.x - left.x - 24.0, TITLE, &ed.title);
        let bpm = sv.grid.map_or_else(|| "no grid".into(), |g| format!("{:.2} BPM", g.0));
        let key = sv
            .key
            .or_else(|| m.as_ref().and_then(|m| m.key).map(|k| sugar_analysis::Key { tonic: k.tonic, minor: k.minor }));
        let key = key.map_or_else(|| "key unknown".into(), |k| format!("{} {}", k.camelot(), k.name()));
        let lock = if sv.locked { "grid confirmed" } else { "grid not confirmed" };
        let facts = format!("{bpm}  ·  {key}  ·  {}  ·  {lock}", length(ed.seconds));
        p.text_in(left.x + 12.0, left.y + 46.0, close.x - left.x - 24.0, SOFT, &facts);
        button(p, s, close, "DONE", Tone::Plain, Tk::Close);
        let mut y = left.y + 62.0;
        // The waveform takes what the controls under it leave: the sections, play and zoom, the pads, a pad's own.
        let per = if left.w - 24.0 >= 8.0 * 56.0 { 8 } else { 4 };
        let tools_here = left.h >= 520.0;
        let keys = !touch && left.h >= 640.0;
        let over = if left.h >= 360.0 { OVERVIEW + 6.0 } else { 0.0 };
        let under = 4.0
            + (TOUCH + GAP) * if tools_here { 3.0 } else { 2.0 }
            + (8 / per) as f32 * (TOUCH + 8.0)
            + if keys { 40.0 } else { 0.0 };
        let wave_h = (left.y + left.h - y - under - over).clamp(70.0, 420.0);
        ed.over_r = Rect::new(left.x + 12.0, y, left.w - 24.0, over - 6.0);
        ed.wave_r = Rect::new(left.x + 12.0, y + over, left.w - 24.0, wave_h);
        let note = book.note(ed.key());
        if over > 0.0 {
            Self::overview(p, s, ed, &sv, m.as_deref());
        }
        Self::wave(p, s, ed, &sv, &note, m.as_deref());
        y += over + wave_h + 4.0;
        if let Some(m) = &m {
            Self::map_strip(p, s, ed, m, Rect::new(ed.wave_r.x, y, ed.wave_r.w, TOUCH));
        } else {
            p.text(ed.wave_r.x, y + 30.0, SOFT, "Not mapped yet: its sections show here once it is");
        }
        y += TOUCH + GAP;
        let mut f = Flow {
            left: left.x + 12.0,
            right: left.x + left.w - 12.0,
            x: left.x + 12.0,
            y,
            top: y,
            foot: left.y + left.h,
        };
        let hearing = ed.heard.is_some();
        f.chip(p, s, if hearing { "STOP" } else { "PLAY" }, hearing, Tk::Hear);
        f.chip(p, s, "ZOOM -", false, Tk::Zoom(-1));
        f.chip(p, s, "ZOOM +", false, Tk::Zoom(1));
        f.chip(p, s, "AI AUTO-CUE", !ed.plan.is_empty(), Tk::Auto);
        f.line();
        // Pads: one row of eight when they are wide enough to touch, else two of four.
        let pw = ((f.right - f.left) - GAP * (per as f32 - 1.0)) / per as f32;
        for (k, name) in PADS.iter().enumerate() {
            let pr = Rect::new(
                f.left + (k % per) as f32 * (pw + GAP),
                f.y + (k / per) as f32 * (TOUCH + 8.0),
                pw,
                TOUCH + 4.0,
            );
            if pr.y + pr.h > f.foot {
                continue;
            }
            Self::pad(p, s, ed, &sv, &note, k, name, pr);
        }
        f.y += (8 / per) as f32 * (TOUCH + 8.0);
        if tools_here {
            Self::pad_tools(p, s, &mut f, ed, &sv);
        }
        if keys {
            let keys = [
                ("Space", "play"),
                ("1-8", "pads"),
                ("← →", "beat"),
                ("+ −", "zoom"),
                ("T", "tap"),
                ("[ ]", "nudge"),
                ("L", "confirm"),
                ("M", "memory"),
                ("I O", "intro, outro"),
                ("Del", "clear pad"),
            ];
            look::key_hints(p, left.x + 12.0, left.y + left.h - 30.0, left.w - 24.0, &keys);
        }
        self.track_panel(p, s, panel, !tools_here, &sv, m.as_deref(), &path);
    }

    /// What the picked pad can do: be named, coloured, made a loop or cleared; a hint while none is picked.
    fn pad_tools(p: &mut Painter, s: &mut State, f: &mut Flow, ed: &Editor, sv: &Saved) {
        if let Some(k) = ed.pick.filter(|&k| sv.cues[k].is_some()) {
            f.chip(p, s, &format!("NAME {}", PADS[k]), false, Tk::Name);
            f.chip(p, s, "COLOUR", false, Tk::Colour);
            for b in [4u8, 8, 16] {
                let on = sv.ends[k].zip(sv.cues[k]).is_some_and(|(e, a)| {
                    let bar = sv.grid.map_or(2.0, |g| 240.0 / g.0) * f64::from(ed.rate);
                    ((e - a) / bar - f64::from(b)).abs() < 0.05
                });
                f.chip(p, s, &format!("LOOP {b}"), on, Tk::Loop(b));
            }
            if sv.ends[k].is_some() {
                f.chip(p, s, "NO LOOP", false, Tk::Loop(0));
            }
            f.chip(p, s, "DELETE", false, Tk::Clear);
        } else {
            f.say(p, SOFT, "Tap an empty pad to set it at the cursor; tap a set pad, then again to hear it");
        }
    }

    /// The whole song in a strip: its loudness, its sections' colours under it, the cues, and a frame round what
    /// the waveform shows.
    fn overview(p: &mut Painter, s: &mut State, ed: &Editor, sv: &Saved, m: Option<&SongMap>) {
        let o = ed.over_r;
        p.rect(o.x, o.y, o.w, o.h, 6.0, theme::WELL);
        let x_at = |sec: f64| o.x + (sec / ed.seconds.max(1.0)) as f32 * o.w;
        if let Some(m) = m {
            for sec in &m.sections {
                let (a, b) = (x_at(sec.start), x_at(sec.end));
                p.rect(a, o.y + o.h - 4.0, (b - a - 1.0).max(1.0), 4.0, 1.0, part_colour(sec.kind));
            }
        }
        let wave = ed.wave.lock().ok().and_then(|w| w.clone()).unwrap_or_default();
        let cols = (o.w / 2.0).max(1.0) as usize;
        let mid = o.y + (o.h - 4.0) * 0.5;
        for c in 0..cols {
            let level = if wave.is_empty() {
                let at = ed.seconds * c as f64 / cols as f64;
                m.and_then(|m| m.bars.iter().rev().find(|b| b.start <= at)).map_or(0.0, |b| f32::from(b.level) / 100.0)
            } else {
                let i = (c * wave.len() / cols).min(wave.len() - 1);
                f32::from(wave[i][0]) / 255.0
            };
            let h = level * (o.h - 8.0) * 0.5;
            p.rect(o.x + c as f32 * 2.0, mid - h, 1.5, h * 2.0, 0.0, fade(rgb(0x8fb8f0), 0x90));
        }
        let rate = f64::from(ed.rate.max(1));
        for k in 0..8 {
            if let Some(at) = sv.cues[k] {
                p.rect(x_at(at / rate) - 1.0, o.y, 2.0, o.h - 4.0, 0.0, CUES[usize::from(sv.colours[k]) % 8]);
            }
        }
        if ed.zoom > 1.0 {
            let (a, b) = (x_at(ed.from), x_at(ed.from + ed.span()));
            p.outlined(a, o.y, (b - a).max(6.0), o.h, 4.0, fade(rgb(0xffffff), 0x14), 1.5, fade(ACCENT, 0xd0));
        }
        p.rect(x_at(ed.cursor) - 0.75, o.y, 1.5, o.h, 0.0, AMBER);
        hit(s, o, t(Tk::Overview));
    }

    fn wave(p: &mut Painter, s: &mut State, ed: &Editor, sv: &Saved, note: &Note, m: Option<&SongMap>) {
        let g = ed.wave_r;
        p.rect(g.x, g.y, g.w, g.h, 10.0, theme::WELL);
        hit(s, g, t(Tk::Wave));
        let rate = f64::from(ed.rate.max(1));
        let shade = |a: f64, b: f64, c: u32, p: &mut Painter| {
            let (x0, x1) = (ed.x_of(a).max(g.x), ed.x_of(b).min(g.x + g.w));
            if x1 > x0 {
                p.rect(x0, g.y, x1 - x0, g.h, 0.0, fade(c, 0x30));
            }
        };
        if let Some((a, b)) = note.intro {
            shade(a, b, rgb(0x56b4e9), p);
        }
        if let Some((a, b)) = note.outro {
            shade(a, b, rgb(0xcc79a7), p);
        }
        for k in 0..8 {
            if let (Some(a), Some(b)) = (sv.cues[k], sv.ends[k]) {
                shade(a / rate, b / rate, CUES[usize::from(sv.colours[k]) % 8], p);
            }
        }
        let wave = ed.wave.lock().ok().and_then(|w| w.clone()).unwrap_or_default();
        let mid = g.y + g.h * 0.5;
        let cols = (g.w / 2.0).max(1.0) as usize;
        let step = g.w / cols as f32;
        let (a, span) = (ed.from / ed.seconds, ed.span() / ed.seconds);
        if !wave.is_empty() {
            for c in 0..cols {
                let at = |c: usize| ((a + span * c as f64 / cols as f64) * wave.len() as f64) as usize;
                let (i0, i1) = (at(c).min(wave.len() - 1), at(c + 1).clamp(at(c) + 1, wave.len()));
                let sl = &wave[i0..i1];
                let peak = sl.iter().map(|v| v[0]).max().unwrap_or(0);
                let rms = sl.iter().map(|v| u32::from(v[1])).sum::<u32>() / sl.len().max(1) as u32;
                let hi = sl.iter().map(|v| u32::from(v[3])).sum::<u32>() / sl.len().max(1) as u32;
                let x = g.x + c as f32 * step;
                let ph = f32::from(peak) / 255.0 * g.h * 0.48;
                let rh = rms as f32 / 255.0 * g.h * 0.48;
                let tint = if hi > 110 { rgb(0x8fd3ff) } else { rgb(0x4a8fe0) };
                p.rect(x, mid - ph, step * 0.8, ph * 2.0, 0.0, fade(tint, 0x70));
                p.rect(x, mid - rh, step * 0.8, rh * 2.0, 0.0, tint);
            }
        } else if let Some(m) = m {
            // Not analysed yet: the map's bar levels stand in.
            for b in &m.bars {
                let x = ed.x_of(b.start);
                if x < g.x || x > g.x + g.w {
                    continue;
                }
                let h = f32::from(b.level) / 100.0 * g.h * 0.45;
                let w = (ed.x_of(b.start + 240.0 / f64::from(m.bpm.max(1.0))) - x - 1.0).max(1.0);
                p.rect(x, mid - h, w, h * 2.0, 0.0, fade(rgb(0x4a8fe0), 0xa0));
            }
        } else {
            theme::centred(p, g, SOFT, "No waveform until the song is analysed");
        }
        // Bar lines once a bar is wide enough to see.
        if let Some((bpm, first)) = sv.grid {
            let bar = 240.0 / bpm.max(1.0);
            let px = bar / ed.span() * f64::from(g.w);
            if px > 12.0 {
                let mut k = ((ed.from - first / rate) / bar).floor();
                loop {
                    let at = first / rate + k * bar;
                    let x = ed.x_of(at);
                    if x > g.x + g.w {
                        break;
                    }
                    if x >= g.x {
                        p.rect(x, g.y, 1.0, g.h, 0.0, fade(rgb(0xffffff), if sv.locked { 0x40 } else { 0x20 }));
                    }
                    k += 1.0;
                }
            }
        }
        for &mc in &note.memory {
            let x = ed.x_of(mc);
            if x >= g.x && x <= g.x + g.w {
                p.rect(x - 1.0, g.y, 2.0, g.h, 0.0, fade(rgb(0xffffff), 0x90));
                p.rect(x - 5.0, g.y + g.h - 8.0, 10.0, 8.0, 2.0, rgb(0xffffff));
            }
        }
        for k in 0..8 {
            let Some(at) = sv.cues[k] else { continue };
            let sec = ed.moved.filter(|m| m.0 == k).map_or(at / rate, |m| m.1);
            let x = ed.x_of(sec);
            if x < g.x || x > g.x + g.w {
                continue;
            }
            let c = CUES[usize::from(sv.colours[k]) % 8];
            p.rect(x - 1.0, g.y, 2.0, g.h, 0.0, c);
            p.rect(x, g.y, 20.0, 20.0, 4.0, c);
            p.text(x + 5.5, g.y + 15.0, Style { colour: rgb(0x101010), ..LABEL }, PADS[k]);
            // The flag's grip, a finger wide, over the waveform's own press.
            let grip = Rect::new((x - TOUCH * 0.25).min(g.x + g.w - TOUCH), g.y, TOUCH, TOUCH.min(g.h));
            hit(s, grip, t(Tk::Cue(k as u8)));
        }
        for (k, c) in ed.plan.iter().enumerate() {
            let x = ed.x_of(c.at);
            // Room for the name up to the next planned cue.
            let room = ed.plan.get(k + 1).map_or(g.x + g.w, |n| ed.x_of(n.at)).min(g.x + g.w) - x - 8.0;
            if x < g.x || x > g.x + g.w {
                continue;
            }
            let col = CUES[usize::from(c.colour) % 8];
            for k in 0..(g.h / 10.0) as usize {
                p.rect(x - 1.0, g.y + k as f32 * 10.0, 2.0, 5.0, 0.0, col);
            }
            let name = format!("{} {}", PADS[c.slot], c.name);
            let name = if p.text_width(LABEL, &name) <= room { name } else { PADS[c.slot].to_string() };
            p.text_in(x + 4.0, g.y + g.h - 8.0, room.max(12.0), Style { colour: col, ..LABEL }, &name);
        }
        let x = ed.x_of(ed.cursor);
        if x >= g.x && x <= g.x + g.w {
            p.rect(x - 1.0, g.y - 2.0, 2.0, g.h + 4.0, 0.0, AMBER);
        }
        if ed.zoom > 1.0 {
            // Where the view is in the whole song.
            let (a, b) = (g.x + (ed.from / ed.seconds) as f32 * g.w, ((ed.span() / ed.seconds) as f32 * g.w).max(6.0));
            p.rect(a, g.y + g.h - 3.0, b, 3.0, 1.5, fade(ACCENT, 0xc0));
        }
    }

    fn map_strip(p: &mut Painter, s: &mut State, ed: &Editor, m: &SongMap, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 8.0, theme::PANEL);
        for (k, sec) in m.sections.iter().enumerate() {
            let (x0, x1) = (ed.x_of(sec.start).max(r.x), ed.x_of(sec.end).min(r.x + r.w));
            if x1 - x0 < 2.0 {
                continue;
            }
            let c = part_colour(sec.kind);
            let b = Rect::new(x0, r.y, x1 - x0 - 1.0, r.h);
            p.rect(b.x, b.y, b.w, b.h, 6.0, fade(c, 0x60));
            p.rect(b.x, b.y + b.h - 4.0, b.w, 4.0, 2.0, c);
            if b.w > p.text_width(LABEL, sec.kind.name()) + 8.0 {
                p.text(b.x + 5.0, b.y + 28.0, Style { colour: TEXT, ..LABEL }, sec.kind.name());
            }
            hit(s, b, t(Tk::Part(k as u16)));
        }
    }

    #[allow(clippy::too_many_arguments, reason = "one pad drawn from the editor's parts")]
    fn pad(p: &mut Painter, s: &mut State, ed: &Editor, sv: &Saved, note: &Note, k: usize, name: &str, r: Rect) {
        let set = sv.cues[k].is_some();
        let c = CUES[usize::from(sv.colours[k]) % 8];
        let picked = ed.pick == Some(k) && set;
        let planned = ed.plan.iter().find(|x| x.slot == k);
        let fill = if set {
            fade(c, if picked { 0xff } else { 0x90 })
        } else if s.pressed(t(Tk::Pad(k as u8))) {
            theme::PRESSED
        } else {
            theme::RAISED
        };
        p.rect(r.x, r.y, r.w, r.h, 12.0, fill);
        if picked {
            p.outlined(r.x, r.y, r.w, r.h, 12.0, 0, 2.0, rgb(0xffffff));
        } else if let Some(x) = planned {
            p.outlined(r.x, r.y, r.w, r.h, 12.0, 0, 2.0, CUES[usize::from(x.colour) % 8]);
        }
        let ink = if set { rgb(0x101010) } else { TEXT };
        p.text(r.x + 8.0, r.y + 20.0, Style { colour: ink, ..look::WORDS }, name);
        let label = match (set, planned) {
            (true, _) if !note.names[k].is_empty() => note.names[k].clone(),
            (true, _) => clock(sv.cues[k].unwrap_or(0.0) / f64::from(ed.rate.max(1))),
            (false, Some(x)) => x.name.clone(),
            (false, None) => "set".into(),
        };
        let st = Style { colour: if set { ink } else { DIM }, ..SOFT };
        p.text_in(r.x + 8.0, r.y + r.h - 9.0, r.w - 12.0, st, &label);
        if sv.ends[k].is_some() {
            p.text(r.x + r.w - 22.0, r.y + 20.0, Style { colour: ink, ..LABEL }, "LP");
        }
        hit(s, r, t(Tk::Pad(k as u8)));
    }

    #[allow(clippy::too_many_arguments, reason = "the panel reads the song's every part")]
    fn track_panel(
        &mut self,
        p: &mut Painter,
        s: &mut State,
        r: Rect,
        tools: bool,
        sv: &Saved,
        m: Option<&SongMap>,
        path: &str,
    ) {
        let (ed, book) = (&mut self.track, &mut self.find.marks);
        p.rect(r.x, r.y, r.w, r.h, 0.0, theme::PANEL);
        p.rect(r.x, r.y, 1.0, r.h, 0.0, theme::SEPARATOR);
        ed.panel = r;
        hit(s, r, t(Tk::Panel));
        let top = r.y + 14.0;
        let mut f = Flow {
            left: r.x + 16.0,
            right: r.x + r.w - 16.0,
            x: r.x + 16.0,
            y: top - ed.scroll,
            top,
            foot: r.y + r.h - 8.0,
        };
        let note = book.note(ed.key());
        if tools {
            f.label(
                p,
                &ed.pick
                    .filter(|&k| sv.cues[k].is_some())
                    .map_or_else(|| "PADS".into(), |k| format!("PAD {}", PADS[k])),
            );
            Self::pad_tools(p, s, &mut f, ed, sv);
        }
        if !ed.plan.is_empty() {
            f.label(p, "AI AUTO-CUE");
            let names: Vec<String> = ed.plan.iter().map(|c| format!("{} {}", PADS[c.slot], c.name)).collect();
            f.say(p, BODY, &names.join("   "));
            f.say(p, SOFT, "On bar lines at the map's sections, never in the middle of a sung line");
            f.button(p, s, "KEEP THESE CUES", Tone::Lead, Tk::AutoKeep);
            f.chip(p, s, "DROP", false, Tk::AutoDrop);
        }
        f.label(p, "BEAT GRID");
        let rate = f64::from(ed.rate.max(1));
        let cat = crate::flow::perceive::profile(s, path).and_then(|p| p.meta.as_ref()).map_or(0.0, |m| m.bpm);
        match sv.grid {
            Some((bpm, first)) => {
                let lock = if sv.locked { "confirmed" } else { "not confirmed" };
                f.say(p, BODY, &format!("{bpm:.2} BPM, first beat at {:.3} s, {lock}", first / rate));
            }
            None => f.say(p, Style { colour: AMBER, ..BODY }, "No grid yet: it comes with the analysis or the map"),
        }
        let suggest = sv.grid.filter(|_| cat > 0.0).map(|g| crate::flow::perceive::reconciled(g.0, false, cat));
        if let Some(b) = suggest.filter(|b| sv.grid.is_some_and(|g| (g.0 - b).abs() > 0.05)) {
            f.say(
                p,
                Style { colour: AMBER, ..SOFT },
                &format!(
                    "The catalogue says {cat:.1} BPM: the grid reads it at {:.2}x",
                    sv.grid.map_or(1.0, |g| g.0 / b)
                ),
            );
            f.chip(p, s, &format!("USE {b:.1}"), false, Tk::Catalogue);
        } else if cat > 0.0 {
            f.say(p, SOFT, &format!("The catalogue agrees: {cat:.1} BPM"));
        }
        f.chip(p, s, "-10 MS", false, Tk::Nudge(-1));
        f.chip(p, s, "+10 MS", false, Tk::Nudge(1));
        f.chip(p, s, "HALF", false, Tk::Half);
        f.chip(p, s, "DOUBLE", false, Tk::Double);
        f.chip(p, s, if ed.taps.len() >= 2 { "TAP ..." } else { "TAP BPM" }, ed.taps.len() >= 2, Tk::Tap);
        f.chip(p, s, if sv.locked { "CONFIRMED" } else { "CONFIRM GRID" }, sv.locked, Tk::Lock);
        f.label(p, "KEY");
        let measured = m.and_then(|m| m.key).map(|k| sugar_analysis::Key { tonic: k.tonic, minor: k.minor });
        let shown = sv.key.or(measured);
        let words = shown.map_or_else(|| "unknown".into(), |k| format!("{} ({})", k.camelot(), k.name()));
        let from = match (sv.key, measured) {
            (Some(_), Some(k)) => format!("set by you; measured {}", k.camelot()),
            (Some(_), None) => "set by you".into(),
            (None, Some(_)) => "measured".into(),
            (None, None) => "not measured yet".into(),
        };
        f.say(p, BODY, &format!("{words}, {from}"));
        f.chip(p, s, "KEY DOWN", false, Tk::KeyStep(-1));
        f.chip(p, s, "KEY UP", false, Tk::KeyStep(1));
        f.chip(p, s, if shown.is_some_and(|k| k.minor) { "TO MAJOR" } else { "TO MINOR" }, false, Tk::KeyMode);
        if sv.key.is_some() {
            f.chip(p, s, "MEASURED", false, Tk::KeyMeasured);
        }
        f.label(p, "ENERGY");
        // One row of ten touching when each is a finger wide, else two of five.
        let per = if f.right - f.left >= 10.0 * TOUCH { 10 } else { 5 };
        f.line();
        for row in 0..10 / per {
            let er = Rect::new(f.left, f.y + row as f32 * (TOUCH + GAP), f.right - f.left, TOUCH);
            if er.y >= f.top && er.y + er.h <= f.foot {
                let e = |k: usize| (row * per + k + 1) as u8;
                segments(p, s, er, per, |k| note.mark.energy == Some(e(k)), |k| Tk::Energy(e(k)));
                let w = er.w / per as f32;
                for k in 0..per {
                    let on = note.mark.energy == Some(e(k));
                    let st = Style { colour: if on { TEXT } else { DIM }, ..look::WORDS };
                    theme::centred(p, Rect::new(er.x + k as f32 * w, er.y, w, er.h), st, &e(k).to_string());
                }
            }
        }
        f.y += (10 / per) as f32 * (TOUCH + GAP);
        f.label(p, "STARS");
        f.line();
        let sr = Rect::new(f.left, f.y, (5.0 * TOUCH).min(f.right - f.left), TOUCH);
        if sr.y >= f.top && sr.y + sr.h <= f.foot {
            segments(p, s, sr, 5, |_| false, |k| Tk::Stars(k as u8 + 1));
            for n in 1..=5u8 {
                let lit = note.mark.rating.is_some_and(|x| x >= n);
                let ink = if lit { look::STAR } else { fade(TEXT, 0x30) };
                look::star(p, (sr.x + sr.w * (f32::from(n) - 0.5) / 5.0, sr.y + sr.h * 0.5), 18.0, ink);
            }
        }
        f.y += TOUCH + GAP;
        f.label(p, "INTRO AND OUTRO");
        let span =
            |v: Option<(f64, f64)>| v.map_or_else(|| "-".into(), |(a, b)| format!("{} to {}", clock(a), clock(b)));
        f.say(p, BODY, &format!("Intro {}   Outro {}", span(note.intro), span(note.outro)));
        f.chip(p, s, "INTRO ENDS AT CURSOR", false, Tk::Mark(0));
        f.chip(p, s, "OUTRO FROM CURSOR", false, Tk::Mark(1));
        if note.intro.is_some() {
            f.chip(p, s, "NO INTRO", false, Tk::Mark(2));
        }
        if note.outro.is_some() {
            f.chip(p, s, "NO OUTRO", false, Tk::Mark(3));
        }
        f.label(p, "MEMORY CUES");
        for (k, &mc) in note.memory.iter().enumerate().take(32) {
            f.chip(p, s, &clock(mc), false, Tk::Mem(k as u8));
            f.chip(p, s, "X", false, Tk::MemDel(k as u8));
        }
        f.chip(p, s, "ADD AT CURSOR", false, Tk::MemAdd);
        if let Some(m) = m.filter(|m| !m.loops.is_empty()) {
            f.label(p, "LOOPS THE MAP FOUND");
            for (k, l) in m.loops.iter().enumerate().take(12) {
                let at = m.bars.get(l.bar as usize).map_or(0.0, |b| b.start);
                f.chip(p, s, &format!("{} BARS AT {}", l.bars, clock(at)), false, Tk::MapLoop(k as u8));
            }
        }
        f.label(p, "TAGS");
        let cats = book.notes().cats.clone();
        let mine: Vec<(usize, Option<String>, String, bool)> = s
            .tags
            .iter()
            .enumerate()
            .map(|(i, (n, songs))| {
                let (c, v) = notes::split_tag(n);
                (i, c.map(str::to_string), v.to_string(), songs.iter().any(|k| k == path))
            })
            .collect();
        for (ci, cat) in cats.iter().map(Some).chain([None]).enumerate() {
            f.line();
            f.say(p, SOFT, cat.map_or("Free", String::as_str));
            for (i, _, v, on) in mine.iter().filter(|x| x.1.as_ref() == cat) {
                f.chip(p, s, v, *on, Tk::Tag(*i as u16));
            }
            f.chip(p, s, "+", false, Tk::TagNew(ci as u8));
        }
        f.line();
        f.chip(p, s, "+ CATEGORY", false, Tk::CategoryNew);
        f.label(p, "COMMENT");
        f.line();
        if f.shown(TOUCH) {
            let cr = Rect::new(f.left, f.y, f.right - f.left, TOUCH);
            p.outlined(cr.x, cr.y, cr.w, cr.h, 10.0, theme::WELL, 1.0, theme::BORDER);
            let (st, text) =
                if note.comment.is_empty() { (SOFT, "Tap to write a comment") } else { (BODY, note.comment.as_str()) };
            p.text_in(cr.x + 12.0, cr.y + 30.0, cr.w - 24.0, st, &text.replace('\n', " "));
            hit(s, cr, t(Tk::Comment));
        }
        f.y += TOUCH;
        f.label(p, "LYRICS AND STEMS");
        let lyr = match ed.kept.lyrics {
            Some(true) => format!("Lyrics kept, timed: {} lines", ed.kept.lines.len()),
            Some(false) => "Lyrics kept, not timed".into(),
            None => "No lyrics kept".into(),
        };
        f.say(p, BODY, &lyr);
        f.chip(p, s, if ed.kept.lyrics.is_some() { "LOOK AGAIN" } else { "FIND LYRICS" }, false, Tk::Lyrics);
        f.line();
        f.say(p, BODY, if ed.kept.stems { "Stems made" } else { "No stems yet" });
        if !ed.kept.stems {
            f.chip(p, s, "MAKE STEMS", false, Tk::Stems);
        }
        f.label(p, "FILE TAGS");
        f.say(p, SOFT, "Off: edits stay in DJ Sugar. On: comment, key and tempo go into the file too");
        f.chip(p, s, if note.write { "WRITE TO FILE: ON" } else { "WRITE TO FILE: OFF" }, note.write, Tk::Write);
        f.line();
        ed.tall = f.y + ed.scroll - r.y + 24.0;
        ed.scroll = ed.scroll.clamp(0.0, (ed.tall - r.h).max(0.0));
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{frame, state, tap};
    use super::*;

    fn open(size: (f32, f32)) -> (State, Painter) {
        let (mut s, mut p) = state(12, size.0, size.1);
        let row = s.prepare.rows[1];
        s.prepare_press(Prep::Row(row));
        frame(&mut s, &mut p, size.0, size.1);
        tap(&mut s, &mut p, Prep::Track(Tk::Open), size);
        assert!(s.prepare.track.is_open(), "{size:?} editor open");
        (s, p)
    }

    #[test]
    fn every_control_is_touch_sized_and_on_screen_at_each_shape() {
        for size in [(2316.0 / 2.6, 1080.0 / 2.6), (1920.0, 1080.0), (800.0, 600.0)] {
            let (s, _) = open(size);
            let mine: Vec<_> = s.hits.iter().filter(|h| matches!(h.target, Target::Prepare(Prep::Track(_)))).collect();
            for h in &mine {
                if matches!(h.target, Target::Prepare(Prep::Track(Tk::Wave | Tk::Overview | Tk::Panel | Tk::Part(_)))) {
                    continue;
                }
                assert!(h.rect.h >= TOUCH - 0.01 && h.rect.w >= TOUCH - 0.01, "{size:?} {:?} {:?}", h.target, h.rect);
                assert!(
                    h.rect.y + h.rect.h <= size.1 + 0.5 && h.rect.x + h.rect.w <= size.0 + 0.5,
                    "{size:?} {:?}",
                    h.target
                );
            }
            for k in 0..8u8 {
                assert!(mine.iter().any(|h| h.target == t(Tk::Pad(k))), "{size:?} pad {k}");
            }
            assert!(mine.iter().any(|h| h.target == t(Tk::Part(3))), "{size:?} sections");
        }
    }

    #[test]
    fn a_pad_is_set_at_the_cursor_named_looped_and_kept_in_the_store() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = open(size);
        let path = s.prepare.track.path.clone().unwrap();
        s.prepare.track.cursor = 10.0;
        tap(&mut s, &mut p, Prep::Track(Tk::Pad(2)), size);
        let sv = s.store.get(&path).expect("kept");
        let rate = f64::from(s.prepare.track.rate);
        assert_eq!(sv.cues[2], Some((10.0 * rate).round()));
        tap(&mut s, &mut p, Prep::Track(Tk::Loop(8)), size);
        let sv = s.store.get(&path).unwrap();
        let bar = 240.0 / sv.grid.unwrap().0 * rate;
        assert!((sv.ends[2].unwrap() - sv.cues[2].unwrap() - 8.0 * bar).abs() < 1.0, "an 8 bar loop");
        tap(&mut s, &mut p, Prep::Track(Tk::Name), size);
        assert_eq!(s.naming_track, Some(2));
        s.track_typed(2, "Big drop");
        assert_eq!(s.prepare.find.marks.note(s.prepare.track.key()).names[2], "Big drop");
        tap(&mut s, &mut p, Prep::Track(Tk::Clear), size);
        assert_eq!(s.store.get(&path).unwrap().cues[2], None);
    }

    #[test]
    fn auto_cue_shows_a_plan_first_and_keeps_it_only_when_asked() {
        let size = (2316.0 / 2.6, 1080.0 / 2.6);
        let (mut s, mut p) = open(size);
        let path = s.prepare.track.path.clone().unwrap();
        tap(&mut s, &mut p, Prep::Track(Tk::Auto), size);
        assert!(!s.prepare.track.plan.is_empty(), "a plan to look at");
        assert!(s.store.get(&path).is_none_or(|sv| sv.cues.iter().all(Option::is_none)), "nothing set yet");
        s.prepare.track.scroll = 0.0;
        frame(&mut s, &mut p, size.0, size.1);
        tap(&mut s, &mut p, Prep::Track(Tk::AutoKeep), size);
        let sv = s.store.get(&path).unwrap();
        assert!(sv.cues.iter().flatten().count() >= 6);
        let n = s.prepare.find.marks.note(s.prepare.track.key());
        assert_eq!(n.names[0], "Intro");
        assert!(n.intro.is_some() && n.outro.is_some(), "intro and outro from the map");
    }

    #[test]
    fn the_grid_halves_doubles_nudges_and_confirms() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = open(size);
        let path = s.prepare.track.path.clone().unwrap();
        let g0 = saved(&s, &path, map::get(Path::new(&path)).as_deref(), s.prepare.track.rate).grid.unwrap();
        tap(&mut s, &mut p, Prep::Track(Tk::Double), size);
        assert_eq!(s.store.get(&path).unwrap().grid.unwrap().0, g0.0 * 2.0);
        tap(&mut s, &mut p, Prep::Track(Tk::Half), size);
        tap(&mut s, &mut p, Prep::Track(Tk::Nudge(1)), size);
        let g = s.store.get(&path).unwrap().grid.unwrap();
        assert_eq!(g.0, g0.0);
        assert!((g.1 - g0.1 - NUDGE * f64::from(s.prepare.track.rate)).abs() < 1e-6);
        tap(&mut s, &mut p, Prep::Track(Tk::Lock), size);
        assert!(s.store.get(&path).unwrap().locked);
    }

    #[test]
    fn key_energy_marks_memory_and_tags_are_kept() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = open(size);
        let path = s.prepare.track.path.clone().unwrap();
        tap(&mut s, &mut p, Prep::Track(Tk::KeyStep(1)), size);
        assert!(s.store.get(&path).unwrap().key.is_some());
        tap(&mut s, &mut p, Prep::Track(Tk::KeyMeasured), size);
        assert!(s.store.get(&path).unwrap().key.is_none());
        tap(&mut s, &mut p, Prep::Track(Tk::Energy(7)), size);
        assert_eq!(s.prepare.find.marks.note(s.prepare.track.key()).mark.energy, Some(7));
        tap(&mut s, &mut p, Prep::Track(Tk::Stars(4)), size);
        assert_eq!(s.prepare.find.marks.note(s.prepare.track.key()).mark.rating, Some(4));
        s.prepare.track.cursor = 30.0;
        tap(&mut s, &mut p, Prep::Track(Tk::MemAdd), size);
        tap(&mut s, &mut p, Prep::Track(Tk::Mark(0)), size);
        let n = s.prepare.find.marks.note(s.prepare.track.key());
        assert_eq!((n.memory.clone(), n.intro), (vec![30.0], Some((0.0, 30.0))));
        s.track_typed(TAG + 1, "dark");
        assert!(s.tags.iter().any(|(n, songs)| n == "Vibe: dark" && songs.contains(&path)));
        frame(&mut s, &mut p, size.0, size.1);
        let i = s.tags.iter().position(|(n, _)| n == "Vibe: dark").unwrap();
        let shown = |s: &State| s.hits.iter().any(|h| h.target == t(Tk::Tag(i as u16)));
        while !shown(&s) && s.prepare.track.scroll < s.prepare.track.tall {
            s.prepare.track.scroll += 100.0;
            frame(&mut s, &mut p, size.0, size.1);
        }
        tap(&mut s, &mut p, Prep::Track(Tk::Tag(i as u16)), size);
        assert!(!s.tags[i].1.contains(&path), "tapped again, the tag comes off");
    }

    #[test]
    fn a_cue_flag_dragged_lands_on_a_beat_and_its_loop_goes_with_it() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = open(size);
        let path = s.prepare.track.path.clone().unwrap();
        s.prepare.track.cursor = 10.0;
        tap(&mut s, &mut p, Prep::Track(Tk::Pad(0)), size);
        tap(&mut s, &mut p, Prep::Track(Tk::Loop(4)), size);
        let before = s.store.get(&path).unwrap();
        s.prepare_press(Prep::Track(Tk::Cue(0)));
        let w = s.prepare.track.wave_r.w;
        let span = s.prepare.track.span();
        // About three seconds right.
        s.prepare_drag(Prep::Track(Tk::Cue(0)), 0.0, 0.0, ((3.0 / span) as f32 * w, 0.0));
        assert!(s.prepare_release((0.0, 0.0)), "the drop is taken");
        let after = s.store.get(&path).unwrap();
        let rate = f64::from(s.prepare.track.rate);
        let (bpm, first) = after.grid.unwrap();
        let beats = (after.cues[0].unwrap() - first) / rate / (60.0 / bpm);
        assert!((beats - beats.round()).abs() < 0.01, "on a beat: {beats}");
        let moved = (after.cues[0].unwrap() - before.cues[0].unwrap()) / rate;
        assert!((moved - 3.0).abs() < 0.6, "moved {moved} s");
        let len = |sv: &Saved| sv.ends[0].unwrap() - sv.cues[0].unwrap();
        assert!((len(&after) - len(&before)).abs() < 1.0, "the loop keeps its length");
    }

    #[test]
    fn keys_set_pads_move_the_cursor_by_beats_and_nudge_the_grid() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = open(size);
        let path = s.prepare.track.path.clone().unwrap();
        let none = Mods::default();
        let key = |s: &mut State, k: Key, m: Mods| assert!(s.prepare_key(k, m), "{k:?} taken");
        key(&mut s, Key::Right, Mods { shift: true, ..none });
        let bar = s.prepare.track.cursor;
        assert!(bar > 1.0 && bar < 3.0, "a bar on: {bar}");
        key(&mut s, Key::Char('3'), none);
        assert!(s.store.get(&path).unwrap().cues[2].is_some(), "pad C set");
        let g0 = s.store.get(&path).unwrap().grid.unwrap();
        key(&mut s, Key::Char(']'), none);
        assert!(s.store.get(&path).unwrap().grid.unwrap().1 > g0.1, "nudged later");
        key(&mut s, Key::Delete, none);
        assert!(s.store.get(&path).unwrap().cues[2].is_none(), "the picked pad cleared");
        frame(&mut s, &mut p, size.0, size.1);
    }

    #[test]
    fn a_section_tapped_is_heard_not_just_named() {
        let size = (1920.0, 1080.0);
        let (mut s, mut p) = open(size);
        tap(&mut s, &mut p, Prep::Track(Tk::Part(3)), size);
        assert!(s.prepare.track.heard.is_some() || s.prep_load.is_some(), "the chorus is played");
        let m = map::get(Path::new(s.prepare.track.path.as_deref().unwrap())).unwrap();
        assert_eq!(s.prepare.track.cursor, m.sections[3].start);
    }

    /// Pictures of the editor on a phone on its side and on a desk, for eyes; written to /tmp/prep/.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures_of_the_track_editor() {
        std::fs::create_dir_all("/tmp/prep").unwrap();
        for (name, w, h, scale) in [("track-side", 2316.0, 1080.0, 2.6), ("track-desk", 1920.0, 1080.0, 1.0)] {
            let size = (w / scale, h / scale);
            let (mut s, mut p) = open(size);
            s.prepare.track.cursor = 40.0;
            tap(&mut s, &mut p, Prep::Track(Tk::Pad(0)), size);
            tap(&mut s, &mut p, Prep::Track(Tk::Auto), size);
            super::super::tests::shoot(&mut s, &mut p, (w, h, scale), name);
        }
    }
}
