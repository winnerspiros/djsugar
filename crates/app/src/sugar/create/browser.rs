//! The browser: instruments and sounds of the player's own, folders of samples, the library's songs and their stems,
//! MIDI files and projects, searched together, each heard before it is taken.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use djsugar_studio::Sample;
use djsugar_studio::instrument::presets::PRESETS;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::{BODY, Cr, Create, Grab, ROW, SMALL, SONG, SUGAR, TEXT, fade, hit, kit, say, sound, sounds};
use crate::create::browse::{self, Found, Index, KINDS, Kept, What};
use crate::create::listen::{self, Look, Setting, Subject};
use crate::create::presets;
use crate::create::sound::Edit;
use crate::create::{SCALES, Sound};
use crate::state::{Key, State, Target};

/// The browser's lists, by the number `Create::browse` holds.
pub const SOUNDS: u8 = 0;
pub const SONGS: u8 = 1;
pub const STEMS: u8 = 2;
pub const FILES: u8 = 3;
pub const KEPT: u8 = 4;
/// Its tabs in the order they stand.
const TABS: [(u8, &str); 5] =
    [(SOUNDS, "SOUNDS"), (FILES, "FILES"), (SONGS, "SONGS"), (STEMS, "STEMS"), (KEPT, "KEPT")];
/// From this wide, the sound picked is shown beside the list instead of over it.
const BESIDE: f32 = 620.0;
/// Up to this wide it is a desktop's docked column, its buttons sized for a pointer; wider, for a finger.
const DOCK: f32 = 320.0;
/// The most rows a list shows; a search narrows it.
const MOST: usize = 5000;

/// What a press in the browser touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Br {
    /// Only one kind of sound, of [`KINDS`], is listed.
    Kind(u8),
    /// The kinds shown to pick from, where they do not all fit over the list.
    Kinds,
    /// Only what sits with the song's tempo and key.
    Fits,
    /// The sound picked: starred, heard or stopped, put on the open channel.
    Star,
    Hear,
    Replace,
    /// Sounds heard in the song's tempo and key, on its beat.
    InTime,
    /// The open channel's sound kept among the player's own.
    Keep,
}

/// What a row can be dragged or added as.
#[derive(Clone, Debug, PartialEq)]
pub enum Browsed {
    Sound(Sound),
    File(PathBuf),
}

/// What a row is.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Sound(Sound),
    /// A sound of the player's own.
    Own(PathBuf),
    /// A bundled sound, written out when it is wanted.
    Pad(&'static str),
    File(PathBuf),
    Song(PathBuf),
    Folder(PathBuf),
    Up,
    Midi(PathBuf),
    Project(PathBuf),
}

/// A row of the list, ready to draw.
#[derive(Clone, Debug)]
struct Row {
    name: String,
    /// What stands small at its end, and the colour it leads with.
    side: String,
    tint: u32,
    pick: Pick,
    star: bool,
}

/// What the rows were made from: they are made again when it changes.
#[derive(Clone, Debug, Default, PartialEq)]
struct Made {
    tab: u8,
    words: String,
    kind: Option<u8>,
    fits: Option<(u32, u8, bool)>,
    dir: Option<PathBuf>,
    songs: usize,
    found: usize,
    kept: u32,
}

/// Something made to hear, its place in the queue of asks, and what it is like.
type Ready = Arc<Mutex<Option<(u64, Option<(Arc<Sample>, Look)>)>>>;

#[derive(Default)]
pub struct Browser {
    kind: Option<u8>,
    kinds_open: bool,
    fits: bool,
    dir: Option<PathBuf>,
    index: Option<Index>,
    kept: Option<Kept>,
    /// Counts changes to what is kept, for the rows to follow.
    changes: u32,
    rows: Vec<Row>,
    made: Option<Made>,
    chosen: Option<Pick>,
    /// Not wanted: sounds are heard as they are.
    as_is: bool,
    asked: u64,
    ready: Ready,
    looks: HashMap<PathBuf, Look>,
    look: Option<Look>,
    pub list: Rect,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser").field("rows", &self.rows.len()).field("chosen", &self.chosen).finish()
    }
}

impl Browser {
    /// Whether it changes by itself: a walk or something to hear under way.
    pub fn busy(&self) -> bool {
        self.index.as_ref().is_some_and(|i| !i.done.load(Ordering::Acquire)) || self.waiting()
    }

    fn waiting(&self) -> bool {
        self.asked > 0
            && self.ready.lock().is_ok_and(|r| r.as_ref().is_none_or(|r| r.0 != self.asked))
            && self.look.is_none()
    }

    fn kept(&mut self) -> &mut Kept {
        self.kept.get_or_insert_with(|| {
            let text = kept_file().filter(|_| !cfg!(test)).and_then(|f| std::fs::read_to_string(f).ok());
            Kept::parse(&text.unwrap_or_default())
        })
    }

    fn keep(&mut self) {
        self.changes += 1;
        let text = self.kept().text();
        if let Some(f) = kept_file().filter(|_| !cfg!(test)) {
            let _ = std::fs::write(f, text);
        }
    }
}

fn kept_file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create-kept.txt"))
}

/// What a sound is kept by among the starred and the recent.
fn key(p: &Pick) -> Option<String> {
    Some(match p {
        Pick::Sound(s) => format!("sound {}", sounds().iter().find(|x| x.1 == *s)?.0),
        Pick::Pad(n) => format!("pad {n}"),
        Pick::Own(f) | Pick::File(f) | Pick::Song(f) | Pick::Folder(f) | Pick::Midi(f) | Pick::Project(f) => {
            f.to_string_lossy().into_owned()
        }
        Pick::Up => return None,
    })
}

/// A sound's kind as its row says it.
fn sound_kind(s: &Sound) -> (&'static str, u32) {
    match s {
        Sound::Synth { .. } => ("SYNTH", kit::NOTE),
        Sound::Bass808 => ("808", kit::NOTE),
        Sound::Preset(n) => (PRESETS.get(usize::from(*n)).map_or("", |p| p.family.name()), kit::NOTE),
        _ => ("DRUM", SUGAR),
    }
}

fn row(name: String, side: impl Into<String>, tint: u32, pick: Pick) -> Row {
    Row { name, side: side.into(), tint, pick, star: false }
}

fn pad_row(name: &'static str) -> Row {
    let stem = Path::new(name).file_stem().unwrap_or_default().to_string_lossy().replace(['-', '_'], " ");
    // "01 kick" is numbered for its folder's order only.
    let stem = stem.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start();
    let stem = if stem.is_empty() || !name.contains('/') { name_of(name) } else { stem.to_owned() };
    row(stem, "PAD", kit::AUDIO, Pick::Pad(name))
}

/// A bundled sound's file name as words.
fn name_of(name: &str) -> String {
    Path::new(name).file_stem().unwrap_or_default().to_string_lossy().replace(['-', '_'], " ")
}

fn file_row(f: &Found) -> Row {
    match f.what {
        What::Folder => row(f.name(), "", kit::TEXT3, Pick::Folder(f.path.clone())),
        What::Midi => row(f.name(), "MIDI", kit::NOTE, Pick::Midi(f.path.clone())),
        What::Project => row(f.name(), "PROJECT", kit::PLAY, Pick::Project(f.path.clone())),
        What::Instrument => row(f.name(), "MULTI", kit::NOTE, Pick::File(f.path.clone())),
        What::Sound => {
            let t = f.told;
            let mut side = t.bpm.map(|b| format!("{b:.0}")).unwrap_or_default();
            if let Some((tonic, minor)) = t.key {
                side += &format!(" {}{}", crate::create::NAMES[usize::from(tonic)], if minor { "m" } else { "" });
            }
            if side.is_empty() {
                side = t.kind.map_or("", |k| KINDS[usize::from(k)].0).into();
            }
            row(
                f.name(),
                side.trim_start(),
                if t.kind.is_some() { SUGAR } else { kit::AUDIO },
                Pick::File(f.path.clone()),
            )
        }
    }
}

impl Create {
    pub(super) fn minor(&self) -> bool {
        SCALES[self.project.scale.min(SCALES.len() - 1)].1.contains(&3)
    }

    /// Makes the rows again when what they are made from changed.
    fn browser_rows(&mut self, s: &State) {
        let minor = self.minor();
        let b = &self.browser;
        let found = b
            .index
            .as_ref()
            .map_or(0, |i| i.count.load(Ordering::Relaxed) * 2 + usize::from(i.done.load(Ordering::Acquire)));
        let now = Made {
            tab: self.browse,
            words: self.find.trim().to_lowercase(),
            kind: b.kind,
            fits: b.fits.then(|| (self.project.bpm.to_bits(), self.project.root, minor)),
            dir: b.dir.clone(),
            songs: if matches!(self.browse, SONGS | STEMS) { s.entries.len() + self.stems.len() } else { 0 },
            found,
            kept: b.changes,
        };
        if self.browser.made.as_ref() == Some(&now) {
            return;
        }
        let mut rows = self.rows_of(s, &now);
        let kept = self.browser.kept();
        rows.truncate(MOST);
        for r in &mut rows {
            r.star = key(&r.pick).is_some_and(|k| kept.starred(&k));
        }
        self.browser.rows = rows;
        self.browser.made = Some(now);
    }

    fn rows_of(&mut self, s: &State, m: &Made) -> Vec<Row> {
        let has = |n: &str| {
            let n = n.to_lowercase();
            m.words.split_whitespace().all(|w| n.contains(w))
        };
        let in_song = |f: &Found| {
            m.kind.is_none_or(|k| f.told.kind == Some(k))
                && (m.fits.is_none() || browse::fits(f.told, self.project.bpm, self.project.root, self.minor()))
        };
        let own = |rows: &mut Vec<Row>| {
            let own = presets::all().into_iter().filter(|(n, _)| has(n));
            rows.extend(own.map(|(n, p)| row(n, "YOURS", kit::PLAY, Pick::Own(p))));
        };
        let mut rows = Vec::new();
        match m.tab {
            SOUNDS => {
                own(&mut rows);
                rows.extend(sounds().iter().filter(|(n, k)| has(n) || has(sound_kind(k).0)).map(|(n, k)| {
                    let (side, tint) = sound_kind(k);
                    row(n.clone(), side, tint, Pick::Sound(k.clone()))
                }));
            }
            SONGS => {
                for e in &s.entries {
                    let Some(path) = e.path() else { continue };
                    let name = format!("{} - {}", e.artist, e.title);
                    if has(&name) {
                        rows.push(row(name, "SONG", kit::AUDIO, Pick::Song(path.to_owned())));
                    }
                }
            }
            STEMS => rows.extend(
                self.stems
                    .iter()
                    .filter(|(n, _)| has(n))
                    .map(|(n, p)| row(n.clone(), "STEM", kit::AUDIO, Pick::File(p.clone()))),
            ),
            FILES if m.words.is_empty() && m.kind.is_none() && m.fits.is_none() => match &m.dir {
                Some(d) => {
                    rows.push(row("Back".into(), "", kit::TEXT3, Pick::Up));
                    rows.extend(browse::folder(d).iter().map(file_row));
                }
                None => {
                    let places = browse::places(self.browser.kept());
                    rows.extend(places.into_iter().map(|(n, d)| row(n, "", kit::TEXT3, Pick::Folder(d))));
                    rows.extend(crate::state::SAMPLES.iter().map(|n| pad_row(n)));
                }
            },
            FILES => {
                let pads = crate::state::SAMPLES.iter().filter(|n| {
                    let f = Found::new(PathBuf::from(n), What::Sound);
                    f.says(&m.words) && in_song(&f)
                });
                rows.extend(pads.map(|n| pad_row(n)));
                let all = self.browser.index.as_ref().map(Index::all).unwrap_or_default();
                let mark = |f: &&Found| match f.what {
                    What::Sound => in_song(f),
                    _ => m.kind.is_none() && m.fits.is_none(),
                };
                // Inside a folder, only what is under it.
                let under = |f: &&Found| m.dir.as_ref().is_none_or(|d| f.path.starts_with(d));
                let found = all.iter().filter(|f| f.says(&m.words)).filter(mark).filter(under);
                rows.extend(found.take(MOST).map(file_row));
            }
            _ => {
                own(&mut rows);
                let kept = self.browser.kept().clone();
                let mut seen = std::collections::HashSet::new();
                for k in kept.stars.iter().chain(&kept.recent).filter(|k| seen.insert((*k).clone())) {
                    let r = if let Some(n) = k.strip_prefix("sound ") {
                        sounds().iter().find(|x| x.0 == n).map(|(n, k)| {
                            let (side, tint) = sound_kind(k);
                            row(n.clone(), side, tint, Pick::Sound(k.clone()))
                        })
                    } else if let Some(n) = k.strip_prefix("pad ") {
                        crate::state::SAMPLES.iter().find(|x| **x == n).map(|n| pad_row(n))
                    } else {
                        let p = PathBuf::from(k);
                        let what =
                            if p.is_dir() { Some(What::Folder) } else { browse::what(&p).filter(|_| p.is_file()) };
                        what.map(|w| file_row(&Found::new(p, w)))
                    };
                    rows.extend(r.filter(|r| has(&r.name)));
                }
            }
        }
        rows
    }

    /// The name of row `i`, as `Cr::Item(i)` counts them, and what it is added as; none for a folder, a MIDI file or a project.
    #[cfg_attr(not(test), allow(dead_code, reason = "a row dragged out to the rack or the song is taken by it"))]
    pub(super) fn browsed(&self, s: &State, i: usize) -> Option<(String, Browsed)> {
        let r = self.browser.rows.get(i)?;
        self.taken(s, &r.pick).map(|b| (r.name.clone(), b))
    }

    fn taken(&self, s: &State, p: &Pick) -> Option<Browsed> {
        Some(match p {
            Pick::Sound(k) => Browsed::Sound(k.clone()),
            Pick::Own(f) => Browsed::Sound(presets::load(f)?.sound),
            Pick::Pad(n) => Browsed::File(pad_file(s, n)?),
            Pick::File(f) | Pick::Song(f) => Browsed::File(f.clone()),
            _ => return None,
        })
    }

    /// Opens a list, looking for what it shows.
    pub(super) fn browse_tab(&mut self, s: &State, tab: u8) {
        self.browse = tab;
        self.scroll[3] = 0.0;
        self.find_stems(s);
        if tab == FILES && self.browser.index.is_none() && !cfg!(test) {
            let places = browse::places(self.browser.kept()).into_iter().map(|p| p.1).collect();
            self.browser.index = Some(Index::start(places));
        }
    }

    /// A row tapped: a folder is gone into, anything else is picked and heard; tapped again, stopped or heard anew.
    pub(super) fn browse_tap(&mut self, s: &mut State, i: usize) {
        let Some(r) = self.browser.rows.get(i).cloned() else { return };
        match &r.pick {
            Pick::Folder(d) => self.go_to(Some(d.clone())),
            Pick::Up => {
                // Up to the places from one of them, else to the folder above.
                let here = self.browser.dir.clone();
                let places = browse::places(self.browser.kept());
                let top = here.as_ref().is_none_or(|h| places.iter().any(|p| p.1 == *h));
                let up = here.as_deref().and_then(Path::parent).map(Path::to_owned);
                self.go_to(up.filter(|_| !top));
            }
            _ => {
                let again = self.browser.chosen.as_ref() == Some(&r.pick);
                self.choose(s, &r);
                let playing = self.live.as_ref().is_some_and(|l| l.listen().at().is_some());
                if again && playing { self.hush() } else { self.hear(s) }
            }
        }
    }

    fn go_to(&mut self, dir: Option<PathBuf>) {
        self.browser.dir = dir;
        self.scroll[3] = 0.0;
    }

    fn choose(&mut self, s: &State, r: &Row) {
        self.picked = match self.taken(s, &r.pick) {
            Some(Browsed::File(f)) => Some((r.name.clone(), f)),
            _ => None,
        };
        self.browser.look = self.picked.as_ref().and_then(|p| self.browser.looks.get(&p.1).cloned());
        self.browser.chosen = Some(r.pick.clone());
    }

    /// Stops what the browser plays.
    pub(super) fn hush(&mut self) {
        if let Some(l) = &self.live {
            l.listen().play(None);
        }
        // Whatever is being made is not wanted any more.
        self.browser.asked += 1;
        if let Ok(mut r) = self.browser.ready.lock() {
            *r = Some((self.browser.asked, None));
        }
    }

    /// Makes the sound picked ready to hear, off this thread.
    fn hear(&mut self, s: &mut State) {
        let Some(pick) = self.browser.chosen.clone() else { return };
        let what = match (&pick, &self.picked) {
            (Pick::Midi(f), _) => Subject::Midi(f.clone()),
            (Pick::Project(f), _) => Subject::Project(f.clone()),
            (_, Some((_, f))) => Subject::File(f.clone()),
            _ => match self.taken(s, &pick) {
                Some(Browsed::Sound(k)) => Subject::Sound(Box::new(k)),
                _ => return,
            },
        };
        if !self.start(s) {
            return;
        }
        let on = Setting {
            bpm: f64::from(self.project.bpm),
            root: self.project.root,
            minor: self.minor(),
            rate: s.out_rate as f32,
            fit: !self.browser.as_is,
        };
        self.browser.asked += 1;
        let (n, slot) = (self.browser.asked, self.browser.ready.clone());
        let made = std::thread::Builder::new().name("create-hear".into()).spawn(move || {
            let got = listen::make(&what, on).map(|(s, l)| (Arc::new(s), l));
            if let Ok(mut r) = slot.lock()
                && r.as_ref().is_none_or(|r| r.0 < n)
            {
                *r = Some((n, got));
            }
        });
        if let Err(e) = made {
            say(s, format!("It cannot be heard: {e}"));
        }
    }

    /// Plays what was made to hear once it is ready.
    pub(super) fn browser_tick(&mut self, s: &mut State) {
        let ready = {
            let Ok(mut r) = self.browser.ready.lock() else { return };
            if r.as_ref().is_none_or(|r| r.0 != self.browser.asked) {
                return;
            }
            match r.as_mut() {
                Some((_, got)) => got.take(),
                None => None,
            }
        };
        let Some((sample, look)) = ready else { return };
        if let Some((_, path)) = &self.picked {
            self.browser.looks.insert(path.clone(), look.clone());
        }
        let on_beat = look.loops && !self.browser.as_is;
        self.browser.look = Some(look);
        if let Some(l) = &self.live {
            l.listen().play(Some((sample, on_beat)));
        } else {
            say(s, "The sound is not running".into());
        }
    }

    pub(super) fn browser_press(&mut self, s: &mut State, t: Br) {
        match t {
            Br::Kind(k) => {
                self.browser.kind = (self.browser.kind != Some(k)).then_some(k);
                self.browser.kinds_open = false;
                self.scroll[3] = 0.0;
            }
            Br::Kinds => self.browser.kinds_open ^= true,
            Br::Fits => {
                self.browser.fits ^= true;
                self.scroll[3] = 0.0;
            }
            Br::Star => {
                // The folder open is starred when nothing in it is picked.
                let here = self.browser.dir.clone().filter(|_| self.browse == FILES).map(Pick::Folder);
                let Some(k) = self.browser.chosen.clone().or(here).as_ref().and_then(key) else { return };
                self.browser.kept().star(&k);
                self.browser.keep();
            }
            Br::Hear => {
                let playing = self.live.as_ref().is_some_and(|l| l.listen().at().is_some());
                if playing { self.hush() } else { self.hear(s) }
            }
            Br::InTime => {
                self.browser.as_is ^= true;
                self.hear(s);
            }
            Br::Replace => self.take(s, true),
            Br::Keep => {
                let Some(dir) = presets::dir() else { return say(s, "There is nowhere to keep it".into()) };
                match presets::save(&self.project, self.channel, &dir) {
                    Ok(p) => {
                        self.browser.changes += 1;
                        let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                        say(s, format!("{name} is kept with your sounds"));
                    }
                    Err(e) => say(s, e),
                }
            }
        }
    }

    /// Takes the sound picked: onto the open channel, or a new one.
    pub(super) fn take(&mut self, s: &mut State, onto: bool) {
        let Some(pick) = self.browser.chosen.clone() else { return say(s, "Pick a sound first".into()) };
        if let Some(k) = key(&pick) {
            self.browser.kept().used(&k);
            self.browser.keep();
        }
        self.hush();
        match &pick {
            Pick::Midi(f) if onto => return self.midi_onto(s, f),
            Pick::Midi(f) => return self.midi_in(s, f),
            Pick::Project(f) if onto => return self.open_file(s, f.clone()),
            Pick::Project(f) => return self.add_project(s, f),
            _ => {}
        }
        let own = if let Pick::Own(f) = &pick { presets::load(f) } else { None };
        let name = match (&own, &self.picked) {
            (Some(c), _) => c.name.clone(),
            (_, Some((n, _))) => n.clone(),
            _ => match &pick {
                Pick::Sound(k) => sounds().iter().find(|x| x.1 == *k).map(|x| x.0.clone()).unwrap_or_default(),
                _ => return,
            },
        };
        let Some(what) = self.taken(s, &pick) else { return };
        let sound = match what {
            Browsed::Sound(k) => k,
            // A stem or a loop follows the song's tempo; a hit or a whole song is kept as it is.
            Browsed::File(f) => {
                let loops = self.browse == STEMS || self.browser.look.as_ref().is_some_and(|l| l.loops);
                Sound::Sample(f, Edit { fit_tempo: loops, ..Edit::default() })
            }
        };
        self.edit();
        if onto {
            self.project.set_sound(self.channel, sound);
            self.project.channels[self.channel].name = name;
        } else {
            self.channel = self.project.add_channel(&name, sound);
        }
        if let Some(own) = own {
            let ch = &mut self.project.channels[self.channel];
            let layers = std::mem::take(&mut ch.layers);
            *ch = crate::create::Channel { id: ch.id, strip: ch.strip, mute: ch.mute, solo: ch.solo, layers, ..own };
        }
        self.clamp();
        self.start(s);
        self.audition();
    }

    /// Up and Down walk the list with the pointer over it or its search open, hearing each; Right hears again,
    /// Left goes up a folder, Enter takes it.
    pub(super) fn browser_key(&mut self, s: &mut State, k: Key) -> bool {
        if self.browser.rows.is_empty() {
            return false;
        }
        let at = self.browser.chosen.as_ref().and_then(|c| self.browser.rows.iter().position(|r| r.pick == *c));
        let last = self.browser.rows.len() - 1;
        let to = match k {
            Key::Down => at.map_or(0, |i| (i + 1).min(last)),
            Key::Up => at.map_or(last, |i| i.saturating_sub(1)),
            Key::Right => {
                self.hear(s);
                return true;
            }
            Key::Left if self.browse == FILES && self.browser.dir.is_some() => {
                self.browse_tap(s, 0);
                return true;
            }
            Key::Enter => {
                let row = at.map(|i| self.browser.rows[i].pick.clone());
                match (at, row) {
                    (Some(i), Some(Pick::Folder(_) | Pick::Up)) => self.browse_tap(s, i),
                    (Some(_), _) => self.take(s, false),
                    _ => {}
                }
                return true;
            }
            _ => return false,
        };
        let r = self.browser.rows[to].clone();
        self.choose(s, &r);
        // Kept in sight.
        let (top, h) = (to as f32 * ROW, self.browser.list.h.max(ROW));
        self.scroll[3] = self.scroll[3].clamp((top + ROW - h).max(0.0), top);
        if !matches!(r.pick, Pick::Folder(_) | Pick::Up) {
            self.hear(s);
        }
        true
    }

    pub(super) fn browser(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.bars.areas[3] = r;
        self.browser_rows(s);
        let beside = r.w >= BESIDE;
        let (list, info) = if beside {
            let w = (r.w * 0.4).min(360.0);
            (Rect::new(r.x, r.y, r.w - w, r.h), Rect::new(r.x + r.w - w, r.y, w, r.h))
        } else {
            let button = if r.w <= DOCK { 40.0 } else { kit::TOUCH };
            let h = if self.browser.chosen.is_some() { 96.0 + 2.0 * button } else { 16.0 + button }.min(r.h * 0.5);
            (Rect::new(r.x, r.y, r.w, r.h - h), Rect::new(r.x, r.y + r.h - h, r.w, h))
        };
        self.browser_list(p, s, list);
        self.browser_info(p, s, info, beside);
    }

    fn browser_list(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let tb = Rect::new(r.x + kit::S2, r.y + kit::S2, r.w - 2.0 * kit::S2, 40.0);
        let on = TABS.iter().position(|t| t.0 == self.browse).unwrap_or(0);
        kit::tabs(p, s, tb, &TABS.map(|t| t.1), (on, on as f32), |n| Target::Create(Cr::BrowseTab(TABS[n].0)));
        // The search over the list: tapped to type into, the words shown in it.
        let fb = Rect::new(r.x + kit::S2, tb.y + tb.h + kit::S2, r.w - 2.0 * kit::S2, 40.0);
        let edge = if self.finding { SUGAR } else { kit::LINE_SOFT };
        p.outlined(fb.x, fb.y, fb.w, fb.h, kit::R2, kit::INK0, 1.0, edge);
        let (gx, gy) = (fb.x + 18.0, fb.y + fb.h * 0.5 - 1.0);
        p.outlined(gx - 5.0, gy - 5.0, 10.0, 10.0, 5.0, 0, 1.5, kit::TEXT3);
        p.line((gx + 4.0, gy + 4.0), (gx + 7.5, gy + 7.5), 1.5, kit::TEXT3);
        let mut line = std::mem::take(&mut self.bars.line);
        line.clear();
        if self.find.is_empty() && !self.finding {
            line.push_str("Search");
        } else {
            line.push_str(&self.find);
            line.push_str(if self.finding { "|" } else { "" });
        }
        let colour = if self.find.is_empty() { kit::TEXT3 } else { TEXT };
        p.text_in(fb.x + 32.0, fb.y + fb.h * 0.5 + 4.5, fb.w - 44.0, Style { colour, ..BODY }, &line);
        self.bars.line = line;
        hit(s, kit::touch(fb), Target::Create(Cr::Find));
        let mut y = fb.y + fb.h + 6.0;
        if self.browse == FILES {
            y = self.browser_kinds(p, s, Rect::new(r.x + kit::S2, y, r.w - 2.0 * kit::S2, 0.0), r.w > DOCK);
            if self.browser.kinds_open && r.w > DOCK {
                return;
            }
        }
        let list = Rect::new(r.x, y, r.w, r.y + r.h - y);
        self.browser.list = list;
        if self.browser.rows.is_empty() {
            let why = match self.browse {
                _ if self.browser.busy() => "Looking...",
                _ if !self.find.trim().is_empty() || self.browser.kind.is_some() || self.browser.fits => {
                    "Nothing found"
                }
                STEMS => "No song's stems are kept yet",
                KEPT => "Star a sound and it is kept here",
                _ => "The library is empty",
            };
            p.text(r.x + 10.0, y + 20.0, SMALL, why);
            return;
        }
        let room = (self.browser.rows.len() as f32 * ROW - list.h).max(0.0);
        self.scroll[3] = self.scroll[3].min(room);
        let first = (self.scroll[3] / ROW).ceil() as usize;
        for (i, row) in self.browser.rows.iter().enumerate().skip(first) {
            let ry = list.y + i as f32 * ROW - self.scroll[3];
            if ry + ROW > list.y + list.h + 0.5 {
                break;
            }
            let b = Rect::new(r.x + kit::S1, ry + 1.0, r.w - 2.0 * kit::S1, ROW - 2.0);
            let t = Target::Create(Cr::Item(i));
            if self.browser.chosen.as_ref() == Some(&row.pick) {
                p.rect(b.x, b.y, b.w, b.h, kit::R2, fade(SUGAR, 0x30));
                p.rect(b.x, b.y + 10.0, 2.0, b.h - 20.0, 1.0, SUGAR);
            } else {
                if s.lit(t) {
                    p.rect(b.x, b.y, b.w, b.h, kit::R2, kit::INK3);
                }
                p.rect(b.x + kit::S3, b.y + b.h + 0.5, b.w - 2.0 * kit::S3, 1.0, 0.0, kit::LINE_SOFT);
            }
            let mid = b.y + b.h * 0.5;
            let tile = Rect::new(b.x + kit::S2, mid - 12.0, 24.0, 24.0);
            match row.pick {
                // A folder is drawn as one, its flap over the left.
                Pick::Folder(_) => {
                    p.rect(tile.x + 2.0, tile.y + 4.0, 9.0, 5.0, 2.0, kit::TEXT3);
                    p.rect(tile.x + 2.0, tile.y + 6.0, 20.0, 14.0, 2.5, kit::TEXT3);
                }
                Pick::Up => {
                    let (x, w) = (tile.x + 12.0, 1.5);
                    p.line((x + 3.0, mid - 6.0), (x - 3.0, mid), w, kit::TEXT2);
                    p.line((x - 3.0, mid), (x + 3.0, mid + 6.0), w, kit::TEXT2);
                }
                _ => {
                    p.rect(tile.x, tile.y, tile.w, tile.h, kit::R2, fade(row.tint, 0x2c));
                    p.rect(tile.x + 8.0, tile.y + 8.0, 8.0, 8.0, 4.0, row.tint);
                }
            }
            let caption = Style { colour: kit::TEXT3, ..kit::CAPTION };
            let kw = p.text_width(caption, &row.side);
            let mut end = b.x + b.w - kit::S3;
            if row.star {
                star(p, (end - 5.0, mid), 6.0, SUGAR);
                end -= 18.0;
            }
            p.text(end - kw, mid + 3.5, caption, &row.side);
            let x = tile.x + tile.w + kit::S3;
            p.text_in(x, mid + 4.0, end - kw - kit::S2 - x, BODY, &row.name);
            hit(s, b, t);
        }
    }

    /// The kinds a sound can be narrowed to, in rows; for a finger, behind one button. Where they end.
    fn browser_kinds(&mut self, p: &mut Painter, s: &mut State, r: Rect, finger: bool) -> f32 {
        let kind = self.browser.kind;
        let fits = ("FITS THE SONG", self.browser.fits, Br::Fits);
        let kinds = KINDS.iter().enumerate().map(|(i, k)| (k.0, kind == Some(i as u8), Br::Kind(i as u8)));
        let mut chips = vec![fits];
        if finger {
            let open = kind.map_or("ANY KIND", |k| KINDS[usize::from(k)].0);
            chips.push((open, kind.is_some() || self.browser.kinds_open, Br::Kinds));
        }
        if !finger || self.browser.kinds_open {
            chips.extend(kinds);
        }
        let h = if finger { kit::TOUCH } else { 28.0 };
        let (mut x, mut y) = (r.x, r.y);
        for (label, on, t) in chips {
            let w = (p.text_width(kit::LABEL, label) + 16.0).max(if finger { kit::TOUCH } else { 0.0 });
            if x + w > r.x + r.w && x > r.x {
                (x, y) = (r.x, y + h + kit::S1);
            }
            let look = if on { kit::Look::On(SUGAR) } else { kit::Look::Plain };
            kit::small(p, s, Rect::new(x, y, w, h), label, look, Target::Create(Cr::Browse(t)));
            x += w + kit::S1;
        }
        y + h + 6.0
    }

    /// The sound picked: its shape with where it plays, what was heard in it, and what to do with it.
    fn browser_info(&mut self, p: &mut Painter, s: &mut State, r: Rect, beside: bool) {
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK2);
        if beside {
            p.rect(r.x, r.y, 1.0, r.h, 0.0, kit::LINE_SOFT);
        } else {
            p.rect(r.x, r.y, r.w, 1.0, 0.0, kit::LINE);
        }
        let inner = Rect::new(r.x + kit::S2, r.y + kit::S2, r.w - 2.0 * kit::S2, r.h - 2.0 * kit::S2);
        let Some(pick) = self.browser.chosen.clone() else {
            let label = format!("KEEP THE SOUND OF {}", self.project.channels[self.channel].name.to_uppercase());
            let b = Rect::new(inner.x, inner.y, inner.w, if r.w <= DOCK { 40.0 } else { kit::TOUCH });
            kit::small(p, s, b, &label, kit::Look::Plain, Target::Create(Cr::Browse(Br::Keep)));
            return;
        };
        let name = self.browser.rows.iter().find(|x| x.pick == pick).map(|x| x.name.as_str());
        let name = name.or(self.picked.as_ref().map(|p| p.0.as_str())).unwrap_or_default().to_owned();
        let playing = self.live.as_ref().and_then(|l| l.listen().at());
        // Its shape, tapped to hear or stop.
        let wave = Rect::new(inner.x, inner.y, inner.w, 48.0);
        p.outlined(wave.x, wave.y, wave.w, wave.h, kit::R2, kit::INK0, 1.0, kit::LINE_SOFT);
        match &self.browser.look {
            Some(l) => {
                let w = (wave.w - 8.0) / l.peaks.len().max(1) as f32;
                let top = l.peaks.iter().copied().fold(0.05f32, f32::max);
                for (i, v) in l.peaks.iter().enumerate() {
                    let h = (v / top * (wave.h - 12.0)).max(1.0);
                    let done = playing.is_some_and(|at| (i as f32) < at * l.peaks.len() as f32);
                    let c = if done { SUGAR } else { fade(kit::AUDIO, 0xa0) };
                    p.rect(wave.x + 4.0 + i as f32 * w, wave.y + (wave.h - h) * 0.5, (w - 0.6).max(0.6), h, 0.0, c);
                }
            }
            None if self.browser.waiting() => kit::centred(p, wave, SMALL, "Making it ready..."),
            None => kit::centred(p, wave, SMALL, "Tap to hear it"),
        }
        hit(s, wave, Target::Create(Cr::Browse(Br::Hear)));
        let mut facts = String::new();
        if let Some(l) = &self.browser.look {
            let secs = l.secs.round() as u32;
            facts = if l.secs < 10.0 { format!("{:.2} s", l.secs) } else { format!("{}:{:02}", secs / 60, secs % 60) };
            if let Some(b) = l.heard.bpm {
                facts += &format!("   {b:.0} BPM");
            }
            if let Some((t, m)) = l.heard.key {
                facts += &format!("   {}{}", crate::create::NAMES[usize::from(t % 12)], if m { "m" } else { "" });
            }
        }
        let fw = p.text_width(SMALL, &facts);
        p.text_in(inner.x + 2.0, wave.y + wave.h + 16.0, inner.w - fw - 12.0, BODY, &name);
        p.text(inner.x + inner.w - fw, wave.y + wave.h + 16.0, SMALL, &facts);
        let y = wave.y + wave.h + 24.0;
        let starred = key(&pick).is_some_and(|k| self.browser.kept().starred(&k));
        let project = matches!(pick, Pick::Project(_));
        let file = matches!(pick, Pick::File(_) | Pick::Song(_) | Pick::Pad(_));
        let mut row = vec![(
            if matches!(pick, Pick::Midi(_) | Pick::Project(_)) { "ADD TO SONG" } else { "+ CHANNEL" },
            true,
            Cr::AddChannel,
        )];
        if file {
            row.push(("+ CLIP", false, Cr::AddClip));
        }
        if project {
            row.push(("OPEN", false, Cr::Browse(Br::Replace)));
        } else {
            let label = if matches!(pick, Pick::Midi(_)) { "INTO CHANNEL" } else { "REPLACE" };
            row.push((label, false, Cr::Browse(Br::Replace)));
        }
        if matches!(pick, Pick::Song(_)) {
            row.push(("+ STEMS", false, Cr::Sound(sound::Sp::Stems)));
        }
        let mut second = vec![(if starred { "STARRED" } else { "STAR" }, starred, Cr::Browse(Br::Star))];
        if file {
            second.push(("IN TIME", !self.browser.as_is, Cr::Browse(Br::InTime)));
        }
        second.push(("KEEP CHANNEL", false, Cr::Browse(Br::Keep)));
        let h = if r.w <= DOCK { 40.0 } else { kit::TOUCH };
        for (k, items) in [row, second].iter().enumerate() {
            let w = (inner.w - kit::S1 * (items.len() - 1) as f32) / items.len() as f32;
            for (i, &(label, on, t)) in items.iter().enumerate() {
                let b = Rect::new(inner.x + i as f32 * (w + kit::S1), y + k as f32 * (h + kit::S1), w, h);
                if b.y + b.h <= r.y + r.h + 1.0 {
                    let look = if on { kit::Look::On(SUGAR) } else { kit::Look::Plain };
                    kit::small(p, s, b, label, look, Target::Create(t));
                }
            }
        }
    }

    /// Opens a list by dragging it: where it was scrolled when the finger came down.
    pub(super) fn item_press(&mut self) {
        self.grab = Some(Grab::Level(self.scroll[3]));
    }

    /// The sound picked is put on the song where it is next tapped.
    pub(super) fn add_clip(&mut self, s: &mut State) {
        if self.picked.is_none() {
            return say(s, "Pick a sound first".into());
        }
        self.hush();
        self.place = 1;
        self.section = SONG;
    }
}

/// A star of five points about `c`, `u` from its middle to a point.
fn star(p: &mut Painter, (x, y): (f32, f32), u: f32, ink: u32) {
    let at = |k: f32| {
        let a = std::f32::consts::TAU * (k / 5.0) - std::f32::consts::FRAC_PI_2;
        (x + a.cos() * u, y + a.sin() * u)
    };
    // Two long triangles and one across make the points.
    for k in 0..5 {
        let k = k as f32;
        p.tri([at(k), at(k + 2.0), (x, y)], 0.3, ink);
    }
}

/// A bundled sound's file, written into the store the first time.
fn pad_file(s: &State, name: &str) -> Option<PathBuf> {
    let dir = crate::create::projects_dir().filter(|_| !cfg!(test)).unwrap_or_else(std::env::temp_dir);
    let path = dir.join("dj-sugar-sounds").join(name);
    if !path.is_file() {
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(&path, s.sample_bytes(name)?).ok()?;
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::super::{BROWSE, RACK};
    use super::*;
    use crate::state::View;

    fn open(tab: u8, w: f32, h: f32) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = BROWSE;
        s.create.browse = tab;
        paint_at(&mut s, w, h);
        s
    }

    fn tap(s: &mut State, t: Cr) {
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, at);
        s.create_release(t, at);
        paint_at(s, 915.0, 412.0);
    }

    #[test]
    fn a_sound_is_picked_by_a_tap_and_added_by_its_button() {
        let mut s = open(SOUNDS, 915.0, 412.0);
        let was = s.create.project.channels.len();
        tap(&mut s, Cr::Item(1));
        assert_eq!(s.create.project.channels.len(), was, "a tap only picks and hears it");
        let (name, what) = s.create.browsed(&s, 1).unwrap();
        tap(&mut s, Cr::AddChannel);
        let c = s.create.project.channels.last().unwrap();
        assert_eq!((c.name.clone(), Browsed::Sound(c.sound.clone())), (name.clone(), what));
        s.create.section = BROWSE;
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Item(3));
        tap(&mut s, Cr::Browse(Br::Replace));
        assert_eq!(s.create.project.channels.len(), was + 1);
        assert_ne!(s.create.project.channels.last().unwrap().name, name, "the open channel took it");
    }

    #[test]
    fn stars_are_found_in_kept_and_keys_walk_the_list() {
        let mut s = open(SOUNDS, 915.0, 412.0);
        tap(&mut s, Cr::Item(2));
        tap(&mut s, Cr::Browse(Br::Star));
        let name = s.create.browsed(&s, 2).unwrap().0;
        tap(&mut s, Cr::BrowseTab(KEPT));
        assert_eq!(s.create.browsed(&s, 0).unwrap().0, name);
        tap(&mut s, Cr::BrowseTab(SOUNDS));
        s.with_create(|c, s| {
            assert!(c.browser_key(s, Key::Down) && c.browser_key(s, Key::Down));
            assert_eq!(c.browser.chosen, Some(c.browser.rows[4].pick.clone()));
            assert!(c.browser_key(s, Key::Enter));
        });
        assert_eq!(s.create.project.channels.last().unwrap().name, sounds()[4].0);
    }

    #[test]
    fn folders_open_and_what_is_in_them_is_searched() {
        let dir = std::env::temp_dir().join(format!("create-files-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Kicks")).unwrap();
        std::fs::write(dir.join("Kicks/deep.wav"), crate::sounds::wav(2, 48_000, &[0.5; 960])).unwrap();
        std::fs::write(dir.join("loop 124.wav"), crate::sounds::wav(2, 48_000, &[0.5; 960])).unwrap();
        let mut s = open(FILES, 915.0, 412.0);
        assert!(s.create.browser.rows.len() > 50, "the bundled sounds are there to begin with");
        s.create.browser.dir = Some(dir.clone());
        let index = Index::start(vec![dir.clone()]);
        while !index.done.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        s.create.browser.index = Some(index);
        paint_at(&mut s, 915.0, 412.0);
        let names = |s: &State| s.create.browser.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&s), ["Back", "Kicks", "loop 124"]);
        tap(&mut s, Cr::Item(1));
        assert_eq!(names(&s), ["Back", "deep"]);
        assert_eq!(s.create.browsed(&s, 0), None);
        assert_eq!(s.create.browsed(&s, 1).unwrap().1, Browsed::File(dir.join("Kicks/deep.wav")));
        tap(&mut s, Cr::Item(0));
        assert_eq!(s.create.browser.dir.as_deref(), Some(dir.as_path()), "up a folder");
        s.create.find = "kick".into();
        paint_at(&mut s, 915.0, 412.0);
        assert!(names(&s).contains(&"deep".to_owned()), "found by its folder's name");
        assert!(!names(&s).contains(&"loop 124".to_owned()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_browser_fits_phones_and_docks_on_a_desktop() {
        for (w, h) in [(915.0, 412.0), (412.0, 915.0), (800.0, 360.0), (1920.0, 1080.0)] {
            for tab in [SOUNDS, FILES, SONGS, STEMS, KEPT] {
                let mut s = open(tab, w, h);
                s.with_create(|c, s| {
                    c.browser_rows(s);
                    if let Some(r) = c.browser.rows.iter().find(|r| !matches!(r.pick, Pick::Folder(_))).cloned() {
                        c.choose(s, &r);
                    }
                });
                paint_at(&mut s, w, h);
                let ours = |t: Target| matches!(t, Target::Create(Cr::Item(_) | Cr::Browse(_) | Cr::BrowseTab(_)));
                for x in s.hits.iter().filter(|x| ours(x.target)) {
                    let r = x.rect;
                    assert!(r.x >= -8.0 && r.x + r.w <= w + 8.0 && r.y + r.h <= h + 6.0, "{w} tab {tab}: {x:?}");
                }
            }
        }
        let s = open(SOUNDS, 1920.0, 1080.0);
        assert_eq!(s.create.section, RACK, "docked, it leaves the switcher");
        assert!(s.rect_of(Target::Create(Cr::Item(0))).is_some());
    }

    /// Typing in the search over a big library stays well inside a frame.
    #[test]
    #[ignore = "a measurement"]
    fn a_big_index_is_searched_fast() {
        let mut s = open(FILES, 1920.0, 1080.0);
        let all: Vec<Found> = (0..60_000)
            .map(|i| Found::new(format!("/samples/Pack {}/Kick {i} 124 Am.wav", i % 300).into(), What::Sound))
            .collect();
        let at = std::time::Instant::now();
        let n = all.iter().filter(|f| f.says("kick 59")).count();
        eprintln!("{n} of 60000 in {:?}", at.elapsed());
        s.create.find = "kick".into();
        let at = std::time::Instant::now();
        paint_at(&mut s, 1920.0, 1080.0);
        eprintln!("a frame in {:?}", at.elapsed());
    }
}
