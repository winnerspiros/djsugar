//! The browser: instruments and sounds of the player's own, folders of samples, the library's songs and their stems,
//! MIDI files and projects, searched together, each heard before it is taken.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use djsugar_studio::Sample;
use djsugar_studio::instrument::presets::{Family, PRESETS};
use djsugar_studio::instrument::{InstrumentSpec, Kind as Inst};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::rack_drop::Browsed;
use super::{BODY, Cr, Create, Icon, ROW, SMALL, SONG, SUGAR, fade, hit, kit, pads, say, sound, sounds};
use crate::create::browse::{self, Found, Index, KINDS, Kept, What};
use crate::create::listen::{self, Look, Setting, Subject};
use crate::create::presets;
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
    [(SOUNDS, "Sounds"), (FILES, "Files"), (SONGS, "Songs"), (STEMS, "Stems"), (KEPT, "Kept")];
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
    /// Only one family of presets is listed.
    Family(u8),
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
    /// The picked song's drums taken as a pattern: what is picked here, or from the rack the song picked last.
    Beat,
    SongBeat,
}

/// What a row is.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Pick {
    Sound(Sound),
    /// A sound of the player's own.
    Own(PathBuf),
    /// A bundled sound, written out when it is wanted.
    Pad(&'static str),
    File(PathBuf),
    Song(PathBuf),
    Folder(PathBuf),
    /// A sound of the FM bank in a file, by its place there.
    Voice(PathBuf, u16),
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
    family: Option<u8>,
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
    /// Only one family of presets, of [`Family::ALL`], is listed.
    family: Option<u8>,
    kinds_open: bool,
    fits: bool,
    dir: Option<PathBuf>,
    index: Option<Index>,
    kept: Option<Kept>,
    /// Counts changes to what is kept, for the rows to follow.
    pub(super) changes: u32,
    rows: Vec<Row>,
    made: Option<Made>,
    pub(super) chosen: Option<Pick>,
    /// Not wanted: sounds are heard as they are.
    as_is: bool,
    asked: u64,
    ready: Ready,
    looks: HashMap<PathBuf, Look>,
    look: Option<Look>,
    pub list: Rect,
    /// The song whose beat is being listened for.
    pub beat: Option<super::browser_beat::Hearing>,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser").field("rows", &self.rows.len()).field("chosen", &self.chosen).finish()
    }
}

impl Browser {
    /// Whether it changes by itself: a walk or something to hear under way.
    pub fn busy(&self) -> bool {
        self.index.as_ref().is_some_and(|i| !i.done.load(Ordering::Acquire)) || self.waiting() || self.beat.is_some()
    }

    fn waiting(&self) -> bool {
        self.asked > 0
            && self.ready.lock().is_ok_and(|r| r.as_ref().is_none_or(|r| r.0 != self.asked))
            && self.look.is_none()
    }

    pub(super) fn kept(&mut self) -> &mut Kept {
        self.kept.get_or_insert_with(|| {
            let text = kept_file().filter(|_| !cfg!(test)).and_then(|f| std::fs::read_to_string(f).ok());
            Kept::parse(&text.unwrap_or_default())
        })
    }

    pub(super) fn keep(&mut self) {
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
        Pick::Voice(f, n) => format!("voice {n} {}", f.display()),
        Pick::Up => return None,
    })
}

/// A sound's kind as its row says it.
fn sound_kind(s: &Sound) -> (&'static str, u32) {
    let (_, tint, kind) = super::sound_mark(s);
    (kind, tint)
}

fn row(name: String, side: impl Into<String>, tint: u32, pick: Pick) -> Row {
    Row { name, side: side.into(), tint, pick, star: false }
}

fn pad_row(name: &'static str) -> Row {
    let stem = Path::new(name).file_stem().unwrap_or_default().to_string_lossy().replace(['-', '_'], " ");
    // "01 kick" is numbered for its folder's order only.
    let stem = stem.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start();
    let stem = if stem.is_empty() || !name.contains('/') { name_of(name) } else { stem.to_owned() };
    row(stem, "Pad", kit::AUDIO, Pick::Pad(name))
}

/// A bundled sound's file name as words.
fn name_of(name: &str) -> String {
    Path::new(name).file_stem().unwrap_or_default().to_string_lossy().replace(['-', '_'], " ")
}

fn file_row(f: &Found) -> Row {
    match f.what {
        What::Folder => row(f.name(), "", kit::TEXT3, Pick::Folder(f.path.clone())),
        What::Bank => row(f.name(), "FM bank", kit::NOTE, Pick::Folder(f.path.clone())),
        What::Midi => row(f.name(), "MIDI", kit::NOTE, Pick::Midi(f.path.clone())),
        What::Project => row(f.name(), "Project", kit::PLAY, Pick::Project(f.path.clone())),
        What::Instrument => row(f.name(), "Multi", kit::NOTE, Pick::File(f.path.clone())),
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
                if t.kind.is_some() { kit::DRUMS } else { kit::AUDIO },
                Pick::File(f.path.clone()),
            )
        }
    }
}

/// The sounds of the FM bank at `file`, those `has` says yes to.
fn bank_rows(file: &Path, has: impl Fn(&str) -> bool) -> Vec<Row> {
    let all = browse::bank(file).into_iter().zip(0u16..);
    all.filter(|(v, _)| has(&v.name)).map(|(v, n)| row(v.name, "FM", kit::NOTE, Pick::Voice(file.into(), n))).collect()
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
            family: b.family,
            fits: b.fits.then(|| (self.project.bpm.to_bits(), self.project.root, minor)),
            dir: b.dir.clone(),
            songs: if matches!(self.browse, SONGS | STEMS) { s.entries.len() + self.stems.len() } else { 0 },
            found,
            kept: b.changes,
        };
        if self.browser.made.as_ref() == Some(&now) {
            return;
        }
        let mut rows = self.browsed_rows(s, &now);
        let kept = self.browser.kept();
        rows.truncate(MOST);
        for r in &mut rows {
            r.star = key(&r.pick).is_some_and(|k| kept.starred(&k));
        }
        self.browser.rows = rows;
        self.browser.made = Some(now);
    }

    fn browsed_rows(&mut self, s: &State, m: &Made) -> Vec<Row> {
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
            rows.extend(own.map(|(n, p)| row(n, "Yours", kit::PLAY, Pick::Own(p))));
        };
        let mut rows = Vec::new();
        match m.tab {
            SOUNDS => {
                if m.family.is_none() {
                    own(&mut rows);
                }
                let of = |k: &Sound| match k {
                    Sound::Preset(n) => PRESETS.get(usize::from(*n)).map(|p| p.family),
                    _ => None,
                };
                let family = m.family.map(|f| Family::ALL[usize::from(f)]);
                let ours = sounds().iter().filter(|(_, k)| family.is_none() || of(k) == family);
                // A preset is found by what it is like too: "warm pad", "techno kick".
                let said = |name: &str, k: &Sound| match super::sound::preset_of(k) {
                    Some(n) if !m.words.is_empty() => format!("{name} {}", super::sound_shelf::says(n)),
                    _ => String::new(),
                };
                rows.extend(ours.filter(|(n, k)| has(n) || has(sound_kind(k).0) || has(&said(n, k))).map(|(n, k)| {
                    let (side, tint) = sound_kind(k);
                    row(n.clone(), side, tint, Pick::Sound(k.clone()))
                }));
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                if m.family.is_none() && !cfg!(test) {
                    let plugins = crate::create::plugins::list().into_iter().filter(|f| f.instrument);
                    rows.extend(
                        plugins
                            .filter(|f| has(&format!("{} {} plugin", f.name, f.maker)))
                            .map(|f| row(f.name, "Plugin", kit::AUTO, Pick::Sound(Sound::Plugin(f.plugin)))),
                    );
                }
            }
            SONGS => {
                for e in &s.entries {
                    let Some(path) = e.path() else { continue };
                    let name = format!("{} - {}", e.artist, e.title);
                    if has(&name) {
                        rows.push(row(name, "Song", kit::AUDIO, Pick::Song(path.to_owned())));
                    }
                }
            }
            STEMS => rows.extend(
                self.stems
                    .iter()
                    .filter(|(n, _)| has(n))
                    .map(|(n, p)| row(n.clone(), "Stem", kit::AUDIO, Pick::File(p.clone()))),
            ),
            FILES if m.dir.as_ref().is_some_and(|d| browse::what(d) == Some(What::Bank) && d.is_file()) => {
                rows.push(row("Back".into(), "", kit::TEXT3, Pick::Up));
                let first = rows.len();
                rows.extend(m.dir.iter().flat_map(|d| bank_rows(d, has)));
                if rows.len() == first && m.words.is_empty() {
                    rows.push(row("No FM sounds in this file".into(), "", kit::TEXT3, Pick::Up));
                }
            }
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
                    } else if let Some((n, f)) = k.strip_prefix("voice ").and_then(|v| v.split_once(' ')) {
                        let pick = n.parse().ok().map(|n| Pick::Voice(f.into(), n));
                        bank_rows(Path::new(f), |_| true).into_iter().find(|r| Some(&r.pick) == pick.as_ref())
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
    pub(super) fn browsed(&self, s: &State, i: usize) -> Option<(String, Browsed)> {
        let r = self.browser.rows.get(i)?;
        self.taken(s, &r.pick).map(|b| (r.name.clone(), b))
    }

    /// Whether `f` is a loop as heard, or a stem, to follow the song's tempo.
    pub(super) fn browsed_loops(&self, f: &Path) -> bool {
        self.browse == STEMS || self.browser.looks.get(f).is_some_and(|l| l.loops)
    }

    fn taken(&self, s: &State, p: &Pick) -> Option<Browsed> {
        Some(match p {
            Pick::Sound(k) => Browsed::Sound(k.clone()),
            Pick::Own(f) => Browsed::Sound(presets::load(f)?.sound),
            Pick::Voice(f, n) => {
                let params = browse::bank(f).into_iter().nth(usize::from(*n))?.knobs;
                Browsed::Sound(Sound::Studio(InstrumentSpec { params, ..InstrumentSpec::new(Inst::Fm) }))
            }
            Pick::Pad(n) => Browsed::File(pad_file(s, n)?),
            Pick::File(f) if browse::what(f) == Some(What::Instrument) => Browsed::Sound(Sound::Multi(f.clone(), 0)),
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
                self.pick_row(s, &r);
                let playing = self.live.as_ref().is_some_and(|l| l.listen().at().is_some());
                if again && playing { self.hush_pick() } else { self.hear_pick(s) }
            }
        }
    }

    fn go_to(&mut self, dir: Option<PathBuf>) {
        if dir.as_ref().is_some_and(|d| browse::what(d) == Some(What::Bank) && d.is_file()) {
            // What found the bank would hide its sounds.
            self.find.clear();
        }
        self.browser.dir = dir;
        self.scroll[3] = 0.0;
    }

    fn pick_row(&mut self, s: &State, r: &Row) {
        self.picked = match self.taken(s, &r.pick) {
            Some(Browsed::File(f)) => Some((r.name.clone(), f)),
            _ => None,
        };
        self.browser.look = self.picked.as_ref().and_then(|p| self.browser.looks.get(&p.1).cloned());
        self.browser.chosen = Some(r.pick.clone());
    }

    /// Stops what the browser plays.
    pub(super) fn hush_pick(&mut self) {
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
    fn hear_pick(&mut self, s: &mut State) {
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
        // Its shape is worth seeing even where there is nothing to play it on, which is said here.
        self.start(s);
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
        self.beat_tick(s);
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
        if matches!(self.browser.chosen, Some(Pick::Sound(Sound::Plugin(_)))) && look.peaks.iter().all(|v| *v < 1e-4) {
            return say(s, "The plugin made no sound: it did not start, or wants a preset first".into());
        }
        let on_beat = look.loops && !self.browser.as_is;
        self.browser.look = Some(look);
        if let Some(l) = &self.live {
            l.listen().play(Some((sample, on_beat)));
        }
    }

    pub(super) fn browser_press(&mut self, s: &mut State, t: Br) {
        match t {
            Br::Kind(k) => {
                self.browser.kind = (self.browser.kind != Some(k)).then_some(k);
                self.browser.kinds_open = false;
                self.scroll[3] = 0.0;
            }
            Br::Family(f) => {
                self.browser.family = (self.browser.family != Some(f)).then_some(f);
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
                if playing { self.hush_pick() } else { self.hear_pick(s) }
            }
            Br::InTime => {
                self.browser.as_is ^= true;
                self.hear_pick(s);
            }
            Br::Beat => self.take_beat(s),
            Br::SongBeat => self.song_beat(s),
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

    /// One of the player's own sounds onto the open channel.
    pub(super) fn take_own(&mut self, s: &mut State, file: PathBuf) {
        self.browser.chosen = Some(Pick::Own(file));
        self.take(s, true);
    }

    /// Takes the sound picked: onto the open channel, or a new one.
    pub(super) fn take(&mut self, s: &mut State, onto: bool) {
        let Some(pick) = self.browser.chosen.clone() else { return say(s, "Pick a sound first".into()) };
        if let Some(k) = key(&pick) {
            self.browser.kept().used(&k);
            self.browser.keep();
        }
        self.hush_pick();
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
                Pick::Voice(f, n) => {
                    browse::bank(f).into_iter().nth(usize::from(*n)).map(|v| v.name).unwrap_or_default()
                }
                _ => return,
            },
        };
        let Some(what) = self.taken(s, &pick) else { return };
        if onto {
            self.edit();
            let sound = self.channel_sound(what);
            self.put_sound(self.channel, &name, sound);
        } else {
            self.new_channel(&name, what);
        }
        if let Some(own) = own {
            let ch = &mut self.project.channels[self.channel];
            let layers = std::mem::take(&mut ch.layers);
            *ch = crate::create::Channel { id: ch.id, strip: ch.strip, mute: ch.mute, solo: ch.solo, layers, ..own };
        }
        self.clamp();
        self.start(s);
        self.audition();
        if self.pads_open() {
            self.section = super::SOUND;
        } else if self.section == super::BROWSE {
            self.section = super::RACK;
        }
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
                self.hear_pick(s);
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
        self.pick_row(s, &r);
        // Kept in sight.
        let (top, h) = (to as f32 * ROW, self.browser.list.h.max(ROW));
        self.scroll[3] = self.scroll[3].clamp((top + ROW - h).max(0.0), top);
        if !matches!(r.pick, Pick::Folder(_) | Pick::Up) {
            self.hear_pick(s);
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
            let rows = match &self.browser.chosen {
                Some(Pick::File(_) | Pick::Song(_) | Pick::Pad(_)) => 3.0,
                Some(_) => 2.0,
                None => 0.0,
            };
            let h = if rows > 0.0 { 92.0 + rows * (button + kit::S1) } else { 16.0 + button }.min(r.h * 0.6);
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
        let find = (self.find.as_str(), "Search");
        let mut y = fb.y + fb.h + 6.0;
        if matches!(self.browse, FILES | SOUNDS) {
            let finger = r.w > DOCK;
            let row = Rect::new(r.x + kit::S2, y, r.w - 2.0 * kit::S2, 0.0);
            // For a finger what narrows the list stands beside the search, to leave the list its room.
            let mut field = fb;
            if finger {
                field.w -= self.browser_narrow(p, s, fb);
            }
            kit::field(p, s, field, Icon::Search, find, self.finding, Target::Create(Cr::Find));
            if !finger || self.browser.kinds_open {
                y = self.browser_kinds(p, s, row, finger);
            } else {
                y += kit::S1;
            }
            if self.browser.kinds_open && finger {
                return;
            }
        } else {
            kit::field(p, s, fb, Icon::Search, find, self.finding, Target::Create(Cr::Find));
        }
        let list = Rect::new(r.x, y, r.w, r.y + r.h - y);
        self.browser.list = list;
        if self.browser.rows.is_empty() {
            let (what, why) = match self.browse {
                _ if self.browser.busy() => ("Looking...", ""),
                _ if !self.find.trim().is_empty()
                    || self.browser.kind.is_some()
                    || self.browser.family.is_some()
                    || self.browser.fits =>
                {
                    ("Nothing found", "Try fewer letters, or any kind")
                }
                STEMS => ("No stems yet", "Split a song from the library"),
                KEPT => ("Nothing kept yet", "Star a sound and it is kept here"),
                _ => ("The library is empty", "Songs you add to it show here"),
            };
            kit::empty(p, Rect::new(r.x, y, r.w, list.h.min(240.0)), Icon::Search, what, why);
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
            kit::row(p, s, b, self.browser.chosen.as_ref() == Some(&row.pick), t);
            let mid = b.y + b.h * 0.5;
            let tile = Rect::new(b.x + kit::S2, mid - 14.0, 28.0, 28.0);
            let mark = match &row.pick {
                Pick::Up => Icon::Left,
                Pick::Folder(_) => Icon::Files,
                Pick::Sound(k) => super::sound_mark(k).0,
                Pick::Own(_) | Pick::Voice(..) => Icon::Sound,
                Pick::Song(_) => Icon::Note,
                Pick::Midi(_) => Icon::Piano,
                Pick::Project(_) => Icon::Song,
                Pick::Pad(_) | Pick::File(_) if self.browse == STEMS => Icon::Stems,
                Pick::Pad(_) | Pick::File(_) => Icon::Drum,
            };
            kit::badge(p, tile, mark, row.tint);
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

    /// The kinds the open list can be narrowed to: sounds by what they are, presets by their family.
    fn kinds(&self) -> Vec<(&'static str, bool, Br)> {
        if self.browse == FILES {
            let kind = self.browser.kind;
            return KINDS.iter().zip(0u8..).map(|(k, i)| (k.0, kind == Some(i), Br::Kind(i))).collect();
        }
        let family = self.browser.family;
        Family::ALL.iter().zip(0u8..).map(|(f, i)| (f.name(), family == Some(i), Br::Family(i))).collect()
    }

    /// For a finger, at the end of the search `r`: a button that opens the kinds, and what fits the song. The room
    /// they take.
    fn browser_narrow(&self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        let picked = self.kinds().into_iter().find(|k| k.1).map(|k| k.0);
        let open = (picked.unwrap_or("Any kind"), picked.is_some() || self.browser.kinds_open, Br::Kinds);
        let fits = ("Fits", self.browser.fits, Br::Fits);
        let mut x = r.x + r.w;
        for (label, on, t) in [open, fits].into_iter().take(if self.browse == FILES { 2 } else { 1 }) {
            let w = (p.text_width(kit::LABEL, label) + 2.0 * kit::S3).max(kit::TOUCH);
            x -= w;
            let look = if on { kit::Look::On(SUGAR) } else { kit::Look::Plain };
            kit::small(p, s, Rect::new(x, r.y - 4.0, w, kit::TOUCH), label, look, Target::Create(Cr::Browse(t)));
            x -= kit::S1;
        }
        r.x + r.w - x + kit::S1
    }

    /// The kinds in rows, to pick one; where they end.
    fn browser_kinds(&mut self, p: &mut Painter, s: &mut State, r: Rect, finger: bool) -> f32 {
        let mut chips = self.kinds();
        if self.browse == FILES && !finger {
            chips.insert(0, ("Fits the song", self.browser.fits, Br::Fits));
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
            let label = format!("Keep the sound of {}", self.project.channels[self.channel].name);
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
            None if self.browser.waiting() && matches!(pick, Pick::Sound(Sound::Plugin(_))) => {
                kit::centred(p, wave, SMALL, "Starting the plugin...");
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
            if matches!(pick, Pick::Midi(_) | Pick::Project(_)) { "Add to song" } else { "Channel" },
            true,
            Cr::AddChannel,
        )];
        if file {
            row.push(("Song", false, Cr::AddClip));
            // Asked for from the wavetable page, that is what it is for.
            if self.wave.asked() {
                row = vec![("Wavetable", true, Cr::Wave(super::wave::Wt::Take)), ("Channel", false, Cr::AddChannel)];
            }
        }
        if project {
            row.push(("Open", false, Cr::Browse(Br::Replace)));
        } else {
            let label = if matches!(pick, Pick::Midi(_)) { "Into channel" } else { "Replace" };
            row.push((label, false, Cr::Browse(Br::Replace)));
        }
        if matches!(pick, Pick::Song(_)) {
            row.push(("Stems", false, Cr::Sound(sound::Sp::Stems)));
        }
        let mut second = vec![(if starred { "Starred" } else { "Star" }, starred, Cr::Browse(Br::Star))];
        if file {
            second.push(("In time", !self.browser.as_is, Cr::Browse(Br::InTime)));
        }
        second.push(("Keep channel", false, Cr::Browse(Br::Keep)));
        let h = if r.w <= DOCK { 40.0 } else { kit::TOUCH };
        let mut third = Vec::new();
        if file {
            third.push(("Edit", false, Cr::Edit(super::edit::Ed::Picked)));
            third.push((if self.pads.cutting() { "Cutting" } else { "Cut to pads" }, false, Cr::Pads(pads::Pd::Chop)));
            if self.pads_open() {
                third.push(("Onto the pad", false, Cr::Pads(pads::Pd::AddPicked)));
            }
            let hears = if self.browser.beat.is_some() { "Listening" } else { "Take its beat" };
            third.push((hears, false, Cr::Browse(Br::Beat)));
        }
        for (k, items) in [row, second, third].iter().enumerate() {
            let w = (inner.w + kit::S1) / items.len().max(1) as f32 - kit::S1;
            for (i, &(label, on, t)) in items.iter().enumerate() {
                let b = Rect::new(inner.x + i as f32 * (w + kit::S1), y + k as f32 * (h + kit::S1), w, h);
                if b.y + b.h <= r.y + r.h + 1.0 {
                    let look = match t {
                        Cr::AddChannel | Cr::Wave(_) if on => kit::Look::Main(SUGAR),
                        _ if on => kit::Look::On(SUGAR),
                        _ => kit::Look::Plain,
                    };
                    kit::small_tool(p, s, b, (super::mark_of(t).map(|m| m.0), label), look, Target::Create(t));
                }
            }
        }
    }

    /// The sound picked is put on the song where it is next tapped.
    pub(super) fn add_clip(&mut self, s: &mut State) {
        if self.picked.is_none() {
            return say(s, "Pick a sound first".into());
        }
        self.hush_pick();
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
    fn a_plugin_that_does_not_start_is_told_of_and_leaves_no_shape() {
        use djsugar_studio::fx::{PluginFormat, PluginRef};
        let mut s = State::new(None, |_| None, None, 48_000);
        let none = PluginRef {
            format: PluginFormat::Clap,
            file: "none.clap".into(),
            id: "n".into(),
            state: None,
            knobs: vec![],
        };
        s.create.browser.chosen = Some(Pick::Sound(Sound::Plugin(none)));
        s.with_create(|c, s| c.hear_pick(s));
        let asked = std::time::Instant::now();
        while s.create.browser.waiting() && asked.elapsed().as_secs() < 60 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        s.toast = None;
        s.with_create(|c, s| c.browser_tick(s));
        assert!(s.create.browser.look.is_none());
        assert!(s.toast.as_ref().is_some_and(|t| format!("{t:?}").contains("made no sound")), "{:?}", s.toast);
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
    fn a_bank_of_fm_sounds_opens_as_a_folder_and_each_is_put_on_a_channel() {
        let dir = std::env::temp_dir().join(format!("create-bank-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Thirty-two sounds of one plain operator, told apart by their names.
        let mut bank = vec![0xF0, 0x43, 0, 9, 0x20, 0];
        for n in 0..32 {
            let mut v = [0u8; 128];
            for o in v[..102].as_chunks_mut::<17>().0 {
                o[..8].copy_from_slice(&[99, 99, 99, 70, 99, 99, 99, 0]);
                (o[14], o[15]) = (80, 2);
            }
            v[117] = 24;
            v[118..].copy_from_slice(format!("Voice {n:<4}").as_bytes());
            bank.extend(v);
        }
        bank.extend([0, 0xF7]);
        std::fs::write(dir.join("rom.syx"), bank).unwrap();
        std::fs::write(dir.join("other.syx"), [0xF0, 0x41, 0xF7]).unwrap();
        let mut s = open(FILES, 915.0, 412.0);
        s.create.browser.dir = Some(dir.clone());
        paint_at(&mut s, 915.0, 412.0);
        let names = |s: &State| s.create.browser.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&s), ["Back", "other", "rom"]);
        tap(&mut s, Cr::Item(1));
        assert_eq!(names(&s), ["Back", "No FM sounds in this file"]);
        tap(&mut s, Cr::Item(1));
        // Found by a search, its sounds are not searched for the bank's own name.
        let index = Index::start(vec![dir.clone()]);
        while !index.done.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        s.create.browser.index = Some(index);
        s.create.find = "rom".into();
        paint_at(&mut s, 915.0, 412.0);
        let row = names(&s).iter().position(|n| n == "rom").expect("found");
        tap(&mut s, Cr::Item(row));
        assert_eq!((names(&s).len(), names(&s)[3].as_str()), (33, "Voice 2"));
        tap(&mut s, Cr::Item(3));
        tap(&mut s, Cr::Browse(Br::Star));
        tap(&mut s, Cr::AddChannel);
        let c = s.create.project.channels.last().unwrap();
        let fm = matches!(&c.sound, Sound::Studio(spec) if spec.kind == Inst::Fm && !spec.params.is_empty());
        assert!(c.name == "Voice 2" && fm, "{c:?}");
        s.create.section = BROWSE;
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::BrowseTab(KEPT));
        assert_eq!(names(&s), ["Voice 2"], "kept by its place in the bank");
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
                        c.pick_row(s, &r);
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
