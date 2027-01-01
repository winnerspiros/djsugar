//! Pads, slices, multi-samples and zones laid out by hand in Create: their sounds decoded once and handed to
//! the studio, a song or loop cut across pads at its hits, and the multi-sample files a device holds.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use djsugar_studio as studio;
use studio::instrument::multi::{self, SoundFont};
use studio::instrument::region::{Looping, Region};
use studio::instrument::{DRUM_PARTS, drum_hit, kits::made};
use studio::onsets::{Hit, Onsets, crossing, cut};

pub use studio::instrument::kit::{BANK, Kit, LAYERS, Layer, Loop, Order, PADS, Pad, Played, Source, Turn};
pub use studio::instrument::map::{Map, Zone};

use super::render::{RATE, put};
use super::sound::{Heard, hear};

/// How many of the hits a new cut takes, 0 to 1.
pub const SENSE: f32 = 0.6;
/// Longer than this in seconds, a song is cut in its busiest bars only.
const LOOP: f64 = 24.0;
/// The beats of a song cut across the pads.
const BEATS: f64 = 16.0;

pub fn read(path: &Path) -> Option<studio::Sample> {
    let t = sugar_decode::file(path).ok()?;
    let (left, right) = t.frames.iter().map(|f| (f[0], f[1])).unzip();
    Some(studio::Sample::stereo(t.rate as f32, left, right))
}

/// A multi-sample ready to play: its regions, each naming a place in `sounds`.
#[derive(Debug, Default)]
pub struct Loaded {
    pub regions: Vec<Region>,
    pub sounds: Vec<Arc<studio::Sample>>,
    /// The file each sound is, where it has one of its own.
    files: Vec<PathBuf>,
}

impl Loaded {
    /// The same as zones to lay out by hand, this being preset `n` of the multi-sample at `path`.
    pub fn map(&self, path: &Path, n: u16) -> Map {
        let zone = |r: &Region| {
            let own = self.files.get(r.sample as usize);
            let name = own.map_or_else(|| format!("{}", r.sample + 1), |f| stem(f));
            let of = || Source::Of { file: path.to_owned(), preset: n, sound: r.sample };
            Zone { name, source: own.map_or_else(of, |f| Source::File(f.clone())), region: r.clone() }
        };
        Map { zones: self.regions.iter().map(zone).collect() }
    }
}

fn stem(f: &Path) -> String {
    f.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn has(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|x| x.eq_ignore_ascii_case(extension))
}

/// The audio files straight in `dir`, by name.
pub fn audio_in(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| ["wav", "flac", "aif", "aiff", "ogg", "opus", "mp3"].iter().any(|x| has(p, x)))
        .collect();
    v.sort();
    v
}

/// Whether a file of a multi-sample is a text, not a sound.
pub fn is_text(path: &Path) -> bool {
    !crate::library::is_audio(path) && !has(path, "sf2")
}

/// What a multi-sample is made of, to go somewhere else in a folder of its own.
#[derive(Debug, Default)]
pub struct Parts {
    /// The multi-sample's own place in that folder; empty when it is the folder.
    pub own: String,
    /// Its files and their places, laid out as they were.
    pub files: Vec<(PathBuf, String)>,
    /// The texts that had to be changed to name a sound at its new place, and where they go.
    pub texts: Vec<(String, String)>,
    /// What it names that is not there.
    pub gone: Vec<PathBuf>,
}

/// Everything the multi-sample at `path` plays, to take along; none when nothing in it can be read.
pub fn parts(path: &Path) -> Option<Parts> {
    let called = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().replace(['\\', ':'], "_");
    if has(path, "sf2") {
        return path.is_file().then(|| Parts {
            own: called(path),
            files: vec![(path.to_owned(), called(path))],
            ..Parts::default()
        });
    }
    let Said { names, files, mut texts, .. } = regions(path)?;
    let dir = if path.is_dir() { path } else { path.parent()? };
    // A sound named by its whole place, or by a name not every system can write, is put beside the text instead.
    let moved = |n: &str| !path.is_dir() && (Path::new(n).is_absolute() || n.contains(':'));
    let mut root = dir;
    let stays = |root: &Path| {
        let mut all = names.iter().zip(&files).filter(|(n, _)| !moved(n)).map(|(_, f)| f).chain(&texts);
        all.all(|f| f.starts_with(root))
    };
    // The folder over all that keep their places.
    while !stays(root) {
        root = root.parent()?;
    }
    let place = |f: &Path| {
        let parts = f.strip_prefix(root).unwrap_or(f).iter();
        parts.map(|p| p.to_string_lossy().replace(['\\', ':'], "_")).collect::<Vec<_>>().join("/")
    };
    let mut out = Parts { own: place(path), ..Parts::default() };
    let beside = place(dir);
    let mut said: Vec<(String, String)> = Vec::new();
    for (name, file) in names.iter().zip(&files) {
        if !file.is_file() {
            out.gone.push(file.clone());
            continue;
        }
        if !moved(name) {
            // Two names, by their capitals, may mean one file.
            if !out.files.iter().any(|f| f.0 == *file) {
                out.files.push((file.clone(), place(file)));
            }
            continue;
        }
        let own = called(file);
        let at = |n: usize| if n == 1 { own.clone() } else { format!("{n} {own}") };
        let within = |name: &str| if beside.is_empty() { name.to_owned() } else { format!("{beside}/{name}") };
        let free = |name: &String| {
            let to = within(name);
            let kept = names.iter().zip(&files).filter(|(n, _)| !moved(n)).map(|(_, f)| place(f));
            !kept.chain(out.files.iter().map(|f| f.1.clone())).any(|f| f.eq_ignore_ascii_case(&to))
        };
        let to = (1..).map(at).find(free)?;
        out.files.push((file.clone(), within(&to)));
        said.push((name.clone(), to));
    }
    // The longest first, so that none is changed inside another.
    said.sort_by_key(|s| std::cmp::Reverse(s.0.len()));
    let mut found = vec![false; said.len()];
    texts.sort();
    texts.dedup();
    for text in &texts {
        let Ok(was) = std::fs::read(text) else { continue };
        let was = String::from_utf8_lossy(&was);
        let mut now = was.clone().into_owned();
        for ((name, to), found) in said.iter().zip(&mut found) {
            *found |= swap(&mut now, name, to);
        }
        if now == was {
            out.files.push((text.clone(), place(text)));
        } else {
            out.texts.push((place(text), now));
        }
    }
    // One whose name no text has in one piece would not be found where it goes.
    let lost = said.iter().zip(found).filter(|(_, found)| !found);
    out.gone.extend(lost.map(|((name, _), _)| PathBuf::from(name)));
    Some(out)
}

/// Puts `to` for every `name` in `text`, either slash between its parts as the text has it (a place may be written
/// with both, as Windows takes); whether it was there.
fn swap(text: &mut String, name: &str, to: &str) -> bool {
    let name = name.replace('\\', "/");
    let mut plain = text.replace('\\', "/");
    let (mut found, mut from) = (false, 0);
    while let Some(at) = plain[from..].find(&name).map(|at| from + at) {
        found = true;
        text.replace_range(at..at + name.len(), to);
        plain.replace_range(at..at + name.len(), &to.replace('\\', "/"));
        from = at + to.len();
    }
    found
}

/// The regions a multi-sample file or folder says, the files they play with the names it has for them, and the
/// texts that say so.
struct Said {
    regions: Vec<Region>,
    names: Vec<String>,
    files: Vec<PathBuf>,
    texts: Vec<PathBuf>,
}

/// `path` with its steps back up taken, so that places in one folder start with it.
fn straight(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        if part == std::path::Component::ParentDir && out.file_name().is_some() {
            out.pop();
        } else {
            out.push(part);
        }
    }
    out
}

fn regions(path: &Path) -> Option<Said> {
    if path.is_dir() {
        let files = audio_in(path);
        let names: Vec<String> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
        return multi::from_names(&names).map(|m| Said { regions: m.regions, names, files, texts: Vec::new() });
    }
    let dir = path.parent()?;
    let text = |p: &Path| std::fs::read(p).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    // A file named with other capitals than it has is found on a system that tells them apart, too.
    let find = |name: &str| {
        let plain = straight(&dir.join(name));
        if plain.exists() {
            return plain;
        }
        let near = name.split('/').fold(dir.to_owned(), |at, part| {
            let same = |e: &std::fs::DirEntry| e.file_name().to_string_lossy().eq_ignore_ascii_case(part);
            let found = std::fs::read_dir(&at).into_iter().flatten().flatten().find(same);
            found.map_or_else(|| at.join(part), |e| e.path())
        });
        straight(&near)
    };
    let texts = std::cell::RefCell::new(vec![path.to_owned()]);
    let m = multi::from_sfz(&text(path)?, &|name| {
        let file = find(&name.replace('\\', "/"));
        let got = text(&file);
        texts.borrow_mut().push(file);
        got
    });
    let files = m.files.iter().map(|f| find(f)).collect();
    Some(Said { regions: m.regions, names: m.files, files, texts: texts.into_inner() })
}

/// Loads preset `n` of the multi-sample at `path`; none when nothing in it can be played.
pub fn load(path: &Path, n: u16) -> Option<Loaded> {
    if has(path, "sf2") {
        let file = std::fs::read(path).ok()?;
        let font = SoundFont::open(&file).ok()?;
        let place = font.presets().get(usize::from(n)).or(font.presets().first())?.0;
        let (regions, sounds) = font.load(place);
        return (!regions.is_empty()).then(|| Loaded {
            regions,
            sounds: sounds.into_iter().map(Arc::new).collect(),
            files: Vec::new(),
        });
    }
    let Said { mut regions, files, .. } = regions(path)?;
    let (mut sounds, mut kept) = (Vec::new(), Vec::new());
    let mut places: Vec<Option<(u32, multi::Marks)>> = Vec::new();
    for f in &files {
        let sound = read(f);
        let marks = sound.as_ref().filter(|_| has(f, "wav")).and_then(|_| std::fs::read(f).ok());
        places.push(sound.map(|s| {
            sounds.push(Arc::new(s));
            kept.push(f.clone());
            (sounds.len() as u32 - 1, marks.map(|b| multi::wav_marks(&b)).unwrap_or_default())
        }));
    }
    regions.retain_mut(|r| {
        let Some((place, marks)) = places.get(r.sample as usize).copied().flatten() else { return false };
        r.sample = place;
        // A loop kept in the file plays unless the text says otherwise.
        if r.loop_frames.is_none() && r.looping != Some(Looping::Off) && !r.one_shot {
            r.loop_frames = marks.looped;
            if marks.looped.is_some() && r.looping.is_none() {
                r.looping = Some(Looping::Forward);
            }
        }
        true
    });
    (!regions.is_empty()).then_some(Loaded { regions, sounds, files: kept })
}

/// The keys and velocities each region of preset `n` covers, without decoding a sound.
pub fn map(path: &Path, n: u16) -> Vec<((u8, u8), (u8, u8))> {
    let all = if has(path, "sf2") { load(path, n).map(|l| l.regions) } else { regions(path).map(|r| r.regions) };
    let mut v: Vec<_> = all.unwrap_or_default().iter().map(|r| (r.keys, r.velocities)).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The names of the presets the multi-sample at `path` has; its own name when it is a single one.
pub fn presets(path: &Path) -> Vec<String> {
    let own = || vec![stem(path)];
    if !has(path, "sf2") {
        return own();
    }
    let file = std::fs::read(path).unwrap_or_default();
    SoundFont::open(&file).map_or_else(|_| Vec::new(), |f| f.presets().into_iter().map(|p| p.1).collect())
}

/// Sounds decoded or made once and kept for the next build.
#[derive(Debug, Default)]
pub struct Sounds {
    drums: HashMap<u8, Arc<studio::Sample>>,
    made: HashMap<String, Option<Arc<studio::Sample>>>,
    multis: HashMap<(PathBuf, u16), Option<Arc<Loaded>>>,
}

impl Sounds {
    pub fn keep(&mut self, path: &Path, n: u16, loaded: Option<Arc<Loaded>>) {
        self.multis.insert((path.to_owned(), n), loaded);
    }

    /// Whether the multi-sample at `path` has been loaded, or tried.
    pub fn has(&self, path: &Path, n: u16) -> bool {
        self.multis.contains_key(&(path.to_owned(), n))
    }

    fn drum(&mut self, n: u8) -> Arc<studio::Sample> {
        self.drums.entry(n).or_insert_with(|| Arc::new(drum_hit(usize::from(n), RATE as f32))).clone()
    }

    fn made(&mut self, name: &str) -> Option<Arc<studio::Sample>> {
        if let Some(s) = self.made.get(name) {
            return s.clone();
        }
        let s = made(name, RATE as f32).map(Arc::new);
        self.made.insert(name.to_owned(), s.clone());
        s
    }

    fn load(&mut self, path: &Path, n: u16) -> Option<Arc<Loaded>> {
        self.multis.entry((path.to_owned(), n)).or_insert_with(|| load(path, n).map(Arc::new)).clone()
    }

    /// `source`'s place in the bank and its length, put there if `placed` has it not yet; `raw` decodes a file.
    fn place(
        &mut self,
        source: &Source,
        placed: &mut HashMap<Source, Option<(u32, usize)>>,
        (sp, bank): (&mut studio::Project, &mut studio::Bank),
        raw: &mut dyn FnMut(&Path) -> Option<Arc<studio::Sample>>,
    ) -> Option<(u32, usize)> {
        if let Some(there) = placed.get(source) {
            return *there;
        }
        let (sound, path) = match source {
            Source::Drum(n) => (Some(self.drum(*n)), Path::new(part_name(*n))),
            Source::Made(name) => (self.made(name), Path::new(name)),
            Source::File(f) => (raw(f), f.as_path()),
            Source::Of { file, preset, sound } => {
                (self.load(file, *preset).and_then(|l| l.sounds.get(*sound as usize).cloned()), file.as_path())
            }
        };
        let got = sound.map(|s| {
            let len = s.len();
            (put(sp, bank, path, s), len)
        });
        placed.insert(source.clone(), got);
        got
    }

    /// The regions `kit` plays, its sounds put in the bank; `raw` decodes a file.
    pub fn kit(
        &mut self,
        kit: &Kit,
        sp: &mut studio::Project,
        bank: &mut studio::Bank,
        mut raw: impl FnMut(&Path) -> Option<Arc<studio::Sample>>,
    ) -> Vec<Region> {
        let mut placed = HashMap::new();
        kit.regions(|source| self.place(source, &mut placed, (sp, bank), &mut raw))
    }

    /// The regions of zones laid out by hand, as [`Sounds::kit`] has a kit's.
    pub fn zones(
        &mut self,
        map: &Map,
        sp: &mut studio::Project,
        bank: &mut studio::Bank,
        mut raw: impl FnMut(&Path) -> Option<Arc<studio::Sample>>,
    ) -> Vec<Region> {
        let mut placed = HashMap::new();
        map.regions(|source| self.place(source, &mut placed, (sp, bank), &mut raw).map(|p| p.0))
    }

    /// The regions of the multi-sample at `path`, its sounds put in the bank.
    pub fn multi(
        &mut self,
        path: &Path,
        n: u16,
        sp: &mut studio::Project,
        bank: &mut studio::Bank,
    ) -> Option<Vec<Region>> {
        let made = self.load(path, n)?;
        let ids: Vec<u32> = made.sounds.iter().map(|s| put(sp, bank, path, s.clone())).collect();
        Some(made.regions.iter().map(|r| Region { sample: ids[r.sample as usize], ..r.clone() }).collect())
    }
}

/// A built-in drum's name.
pub fn part_name(n: u8) -> &'static str {
    DRUM_PARTS[usize::from(n).min(DRUM_PARTS.len() - 1)]
}

/// A sound picked for a zone: where it goes, from its name, the file's own word or its pitch as heard.
#[derive(Debug)]
pub struct Found {
    pub sound: Arc<studio::Sample>,
    /// Its key, its cents after the point.
    pub key: f32,
    pub looped: Option<(usize, usize)>,
}

/// Reads the file at `path` for a zone; `key` is where it goes when nothing tells.
pub fn found(path: &Path, key: u8) -> Option<Found> {
    let sound = read(path)?;
    let marks = if has(path, "wav") { std::fs::read(path).map(|b| multi::wav_marks(&b)).ok() } else { None };
    let marks = marks.unwrap_or_default();
    let said = multi::key_in(&path.to_string_lossy()).or(marks.root).map(f32::from);
    let heard = studio::pitch::note(&sound, 0, sound.len());
    // The note heard says how far off a said one is, unless it is another note.
    let key = match (said, heard) {
        (Some(s), Some(h)) if (h - s).abs() < 0.6 => h,
        (Some(s), _) => s,
        (None, h) => h.unwrap_or(f32::from(key)),
    };
    Some(Found { sound: Arc::new(sound), key, looped: marks.looped })
}

/// Frames to a bar of the drawn wave.
const BIN: usize = 256;

/// A sound as the pads show it: its peaks, and what was heard in it.
#[derive(Debug)]
pub struct Look {
    pub source: Source,
    peaks: Vec<f32>,
    pub frames: usize,
    pub seconds: f64,
    pub heard: Heard,
    pub onsets: Onsets,
    /// The markers in its file, as shares.
    pub marks: Vec<f32>,
    /// How far into each [`BIN`] the sound is nearest to nothing: where a cut there makes no click.
    calm: Vec<u8>,
}

/// A source's sound by itself, for work beside the screen.
pub fn sound(source: &Source) -> Option<Arc<studio::Sample>> {
    Some(match source {
        Source::Drum(n) => Arc::new(drum_hit(usize::from(*n), RATE as f32)),
        Source::Made(name) => Arc::new(made(name, RATE as f32)?),
        Source::File(f) => Arc::new(read(f)?),
        Source::Of { file, preset, sound } => load(file, *preset)?.sounds.get(*sound as usize)?.clone(),
    })
}

impl Look {
    pub fn of(source: &Source) -> Option<Self> {
        let sound = sound(source)?;
        Some(Self::new(source.clone(), &sound))
    }

    fn new(source: Source, s: &studio::Sample) -> Self {
        let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let peaks = s.left.chunks(BIN).zip(s.right.chunks(BIN)).map(|(l, r)| peak(l).max(peak(r))).collect();
        let heard = if matches!(source, Source::File(_)) { hear(s) } else { Heard::default() };
        let seconds = s.len() as f64 / f64::from(s.rate);
        let frames = s.len();
        let marks = if let Source::File(f) = &source { super::cue::read(f) } else { Vec::new() };
        let marks = marks.iter().filter(|m| **m < frames).map(|&m| (m as f64 / frames as f64) as f32).collect();
        let level = |(l, r): (&f32, &f32)| (l + r).abs();
        let least = |(l, r): (&[f32], &[f32])| {
            let at = l.iter().zip(r).map(level).enumerate().min_by(|a, b| a.1.total_cmp(&b.1));
            at.map_or(0, |a| a.0 as u8)
        };
        let calm = s.left.chunks(BIN).zip(s.right.chunks(BIN)).map(least).collect();
        Self { source, peaks, frames, seconds, heard, onsets: Onsets::find(s), marks, calm }
    }

    /// The place about share `at` where a cut makes the least of a click: within six milliseconds at 44.1 kHz.
    pub fn calm(&self, at: f32) -> f32 {
        let bin = self.frame(at) / BIN;
        self.calm.get(bin).map_or(at, |&k| ((bin * BIN + usize::from(k)) as f64 / self.frames as f64) as f32)
    }

    /// The hit nearest to share `at`, when it is no more than `reach` away.
    pub fn hit_near(&self, at: f32, reach: f32) -> Option<f32> {
        let share = |h: &Hit| (h.at as f64 / self.frames.max(1) as f64) as f32;
        let near = self.onsets.hits().iter().map(share).min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()));
        near.filter(|h| (h - at).abs() <= reach)
    }

    /// The part between shares `span` cut every `beats` of its tempo `bpm`, the last slice what is left; cut on the
    /// hit where one is struck near the line. They may be more than there are pads.
    pub fn every(&self, span: (f32, f32), beats: f64, bpm: f64) -> Vec<(f32, f32)> {
        let step = (beats * 60.0 / bpm.max(1.0) / self.seconds.max(1e-6)) as f32;
        let n = ((span.1 - span.0) / step - 0.05).ceil().max(1.0) as usize;
        let line = |i: usize| span.0 + step * i as f32;
        self.between(
            span,
            (1..n).map(|i| self.hit_near(line(i), step * 0.12).unwrap_or_else(|| self.calm(line(i)))),
            span.1,
        )
    }

    /// The same part cut at the markers in its file.
    pub fn at_marks(&self, span: (f32, f32)) -> Vec<(f32, f32)> {
        let inside = self.marks.iter().copied().filter(|m| *m > span.0 && *m < span.1);
        self.between(span, inside.take(PADS - 1), span.1)
    }

    /// The parts between `cuts`, in order; none shorter than two milliseconds.
    fn between(&self, span: (f32, f32), cuts: impl Iterator<Item = f32>, end: f32) -> Vec<(f32, f32)> {
        let least = (0.002 / self.seconds.max(1e-6)) as f32;
        let end = end.min(span.1);
        let mut at = vec![span.0];
        for c in cuts {
            if c > at[at.len() - 1] + least && c < end - least {
                at.push(c);
            }
        }
        at.push(end);
        at.windows(2).map(|w| (w[0], w[1])).collect()
    }

    /// The loudest sample between shares `from` and `to`.
    pub fn peak(&self, from: f32, to: f32) -> f32 {
        let bin = |share: f32| (f64::from(share.clamp(0.0, 1.0)) * self.frames as f64 / BIN as f64) as usize;
        let a = bin(from).min(self.peaks.len());
        let b = bin(to).max(a + 1).min(self.peaks.len());
        self.peaks[a..b].iter().copied().fold(0.0, f32::max)
    }

    fn shares(&self, slices: &[(usize, usize)]) -> Vec<(f32, f32)> {
        let share = |f: usize| (f as f64 / self.frames.max(1) as f64) as f32;
        slices.iter().map(|&(a, b)| (share(a), share(b))).collect()
    }

    fn frame(&self, share: f32) -> usize {
        ((f64::from(share) * self.frames as f64).round() as usize).min(self.frames)
    }

    /// The part between shares `span` cut at the hits taken at `sense`, or the clearest when that is more
    /// than `most` slices.
    pub fn at_hits(&self, span: (f32, f32), sense: f32, most: usize) -> Vec<(f32, f32)> {
        let (a, b) = (self.frame(span.0), self.frame(span.1));
        let within = |at: Vec<usize>| at.into_iter().filter(|f| (a..b).contains(f)).map(|f| f - a).collect::<Vec<_>>();
        let mut at = within(self.onsets.at(sense));
        let mut n = self.onsets.hits().len();
        while at.len() >= most && n > 0 {
            n = n.min(n * most / at.len().max(1)).saturating_sub(1);
            at = within(self.onsets.clearest(n));
        }
        // A first hit this close to the start is the start: the breath before it is no slice.
        let least = self.frames.min((self.frames as f64 / self.seconds.max(1e-6) * 0.03) as usize);
        self.shares(&cut(&at, b - a, least).iter().map(|&(x, y)| (x + a, y + a)).collect::<Vec<_>>())
    }

    /// The same part cut in `n` equal slices.
    pub fn equal(&self, span: (f32, f32), n: usize) -> Vec<(f32, f32)> {
        let n = n.clamp(1, PADS);
        let at = |i: usize| span.0 + (span.1 - span.0) * i as f32 / n as f32;
        self.between(span, (1..n).map(|i| self.calm(at(i))), span.1)
    }

    /// Where to cut the part between shares `span` in two: its clearest hit well inside, else its middle.
    pub fn middle(&self, span: (f32, f32)) -> f32 {
        let share = |f: usize| (f as f64 / self.frames.max(1) as f64) as f32;
        let edge = (span.1 - span.0) * 0.1;
        let inside = |h: &&Hit| (span.0 + edge..span.1 - edge).contains(&share(h.at));
        let hit = self.onsets.hits().iter().filter(inside).max_by(|a, b| a.clear.total_cmp(&b.clear));
        hit.map_or_else(|| self.calm((span.0 + span.1) * 0.5), |h| share(h.at))
    }
}

/// A loop cut across pads at its hits; of a whole song, its busiest [`BEATS`]. With what it looks like and its
/// sound.
pub fn chop(path: &Path, sense: f32) -> Option<(Kit, Look, Arc<studio::Sample>)> {
    let s = read(path)?;
    if s.is_empty() {
        return None;
    }
    let mut look = Look::new(Source::File(path.to_owned()), &s);
    let span = if look.seconds > LOOP { busiest(&s, &look) } else { (0.0, 1.0) };
    if span == (0.0, 1.0) {
        look.heard.bpm = look.heard.bpm.map(|b| whole_beats(look.seconds, b));
    }
    let bpm = look.heard.bpm.map(|b| b as f32);
    Some((Kit::slices(path, &look.at_hits(span, sense, PADS), bpm), look, Arc::new(s)))
}

/// Every slice of the loop `kit` is cut from as a WAV in a folder of its own in `dir`; how many there are.
pub fn slices_to_files(kit: &Kit, dir: &Path) -> Result<usize, String> {
    use djsugar_engine::audio_out::{AudioFormat, write_file};
    let file = kit.cut.as_ref().ok_or("These pads are no loop")?;
    let s = read(file).ok_or("The loop could not be read")?;
    let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let own = (1..).map(|n| dir.join(if n == 1 { name.clone() } else { format!("{name}-{n}") })).find(|p| !p.exists());
    let own = own.ok_or("No room to keep them")?;
    std::fs::create_dir_all(&own).map_err(|e| format!("{}: {e}", own.display()))?;
    let frame = |share: f32| ((f64::from(share) * s.len() as f64).round() as usize).min(s.len());
    let parts: Vec<(f32, f32)> = (0..kit.pads.len()).filter_map(|i| kit.slice(i)).collect();
    for (i, part) in parts.iter().enumerate() {
        let at = frame(part.0)..frame(part.1).max(frame(part.0));
        let flat: Vec<f32> = s.left[at.clone()].iter().zip(&s.right[at]).flat_map(|(l, r)| [*l, *r]).collect();
        let path = own.join(format!("{name} {:02}.wav", i + 1));
        write_file(&path, AudioFormat::Wav(24), s.rate as u32, &flat)
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(parts.len())
}

/// The tempo a loop `seconds` long has when it lasts a whole number of beats, if `bpm` was all but that.
fn whole_beats(seconds: f64, bpm: f64) -> f64 {
    let beats = seconds * bpm / 60.0;
    let whole = beats.round();
    if whole >= 1.0 && (beats - whole).abs() < 0.03 * beats.sqrt() { whole * 60.0 / seconds } else { bpm }
}

/// The [`BEATS`] of the song with the most in them, from a beat on, as shares.
fn busiest(s: &studio::Sample, look: &Look) -> (f32, f32) {
    let rate = f64::from(s.rate);
    let frames: Vec<[f32; 2]> = s.left.iter().zip(&s.right).map(|(l, r)| [*l, *r]).collect();
    let grid = sugar_analysis::grid(s.rate as u32, &frames);
    let (first, beat) = grid.map_or((0.0, rate * 0.5), |g| (g.first_beat.max(0.0), rate * 60.0 / g.bpm));
    let long = beat * BEATS;
    let hits = look.onsets.hits();
    let within = |from: f64| {
        let lo = hits.partition_point(|h| (h.at as f64) < from);
        let hi = hits.partition_point(|h| (h.at as f64) < from + long);
        hits[lo..hi].iter().map(|h| h.clear).sum::<f32>()
    };
    let starts = (0..).map(|k| first + f64::from(k) * beat * 4.0).take_while(|f| f + long <= s.len() as f64);
    let from = starts.max_by(|a, b| within(*a).total_cmp(&within(*b))).unwrap_or(0.0);
    let near = |f: f64| crossing(s, f as usize, (rate * 0.002) as usize) as f64 / s.len() as f64;
    (near(from) as f32, near((from + long).min(s.len() as f64)) as f32)
}

/// How deep folders are looked through for multi-samples and kits, and how many entries at most.
pub const DEPTH: usize = 4;
pub const ENTRIES: usize = 20_000;

/// The multi-samples in `dirs`: SFZ files, SoundFonts, and folders of samples named by their notes.
pub fn find(dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut looked = 0;
    let mut todo: Vec<(PathBuf, usize)> = dirs.into_iter().map(|d| (d, 0)).collect();
    let mut seen = std::collections::HashSet::new();
    while let Some((dir, deep)) = todo.pop() {
        if !seen.insert(dir.clone()) || looked > ENTRIES {
            continue;
        }
        let from = found.len();
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            looked += 1;
            let path = e.path();
            if e.file_type().is_ok_and(|k| k.is_dir()) {
                if deep < DEPTH && !e.file_name().to_string_lossy().starts_with('.') {
                    todo.push((path, deep + 1));
                }
            } else if has(&path, "sfz") || has(&path, "sf2") {
                found.push(path);
            }
        }
        // The samples beside an SFZ are its own.
        if found.len() == from {
            let names: Vec<String> = audio_in(&dir).iter().map(|f| f.to_string_lossy().into_owned()).collect();
            if names.len() > 1 && multi::from_names(&names).is_some() {
                found.push(dir);
            }
        }
    }
    found.sort_by_cached_key(|p| p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase());
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_found_written_with_either_slash() {
        let mut text = String::from("sample=C:\\Temp\\x\\Songs/my take.wav key=1\nsample=C:/Temp/x/Songs/my take.wav");
        assert!(swap(&mut text, "C:/Temp/x/Songs/my take.wav", "1 my take.wav"));
        assert_eq!(text, "sample=1 my take.wav key=1\nsample=1 my take.wav");
        assert!(!swap(&mut text, "C:/Temp/x/gone.wav", "gone.wav"));
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("create-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, frames: usize, at: impl Fn(usize) -> f32) {
        let flat: Vec<f32> = (0..frames).flat_map(|i| [at(i); 2]).collect();
        std::fs::write(path, crate::sounds::wav(2, RATE, &flat)).unwrap();
    }

    /// Eight decaying hits a half beat apart at 120, the last bar of silence left out: two bars less a beat.
    fn beat(frames: usize) -> impl Fn(usize) -> f32 {
        move |i| {
            let per = RATE as usize / 4;
            let into = i % per;
            let level = if (i / per).is_multiple_of(2) { 0.9 } else { 0.5 };
            if i >= frames { 0.0 } else { (-(into as f32) / 1500.0).exp() * level * (into as f32 * 0.09).sin() }
        }
    }

    #[test]
    fn a_loop_is_cut_across_pads_at_its_hits() {
        let dir = folder("chop");
        let path = dir.join("beat.wav");
        let long = 4 * RATE as usize;
        write(&path, long, beat(long));
        let (kit, look, _) = chop(&path, 1.0).unwrap();
        assert_eq!(kit.pads.len(), 16, "{:?}", look.onsets.hits());
        for i in 0..16 {
            let (a, _) = kit.slice(i).unwrap();
            assert!((a - i as f32 / 16.0).abs() < 0.002, "slice {i} at {a}");
        }
        assert_eq!(kit.span(), Some((0.0, 1.0)));
        let bpm = kit.bpm.expect("a tempo is heard");
        assert!((bpm / 120.0).log2().fract().abs() < 0.01, "{bpm}");
        assert!(look.peak(0.0, 0.01) > 0.5 && look.peak(0.055, 0.06) < 0.05);
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.002 && (a.1 - b.1).abs() < 0.002;
        assert!(near(look.equal((0.5, 1.0), 4)[1], (0.625, 0.75)));
        // Every beat of its eight, the hits on the lines; and a whole bar and a half of one and a half.
        let beats = look.every((0.0, 1.0), 1.0, 120.0);
        assert_eq!(beats.len(), 8);
        assert!(beats.iter().enumerate().all(|(i, b)| near(*b, (i as f32 / 8.0, (i + 1) as f32 / 8.0))), "{beats:?}");
        let bars = look.every((0.0, 0.75), 4.0, 120.0);
        assert!(bars.len() == 2 && near(bars[1], (0.5, 0.75)), "{bars:?}");
        let little = look.every((0.0, 0.51), 1.0, 120.0);
        assert_eq!(little.last().unwrap().1, 0.51, "too little left for a slice goes with the last");
        assert_eq!(look.every((0.0, 1.0), 0.0625, 120.0).len(), 128, "to the end, though no kit holds them");
        assert_eq!(look.at_marks((0.0, 1.0)), [(0.0, 1.0)], "no markers, no cuts");
        // A last line whose hit lies past the end is no cut: no slice ends before it starts.
        let odd = look.every((0.0, 0.4999), 1.95, 120.0);
        assert!(odd.iter().all(|p| p.1 > p.0) && odd.last().unwrap().1 <= 0.5, "{odd:?}");
        assert!((look.middle((0.0, 0.12)) - 0.0625).abs() < 0.002, "{}", look.middle((0.0, 0.12)));
        assert!((look.middle((0.01, 0.05)) - 0.03).abs() < 0.002, "no hit inside: its middle");
        assert_eq!(look.hit_near(0.13, 0.01).map(|h| (h * 16.0).round()), Some(2.0));
        assert!(look.hit_near(0.09, 0.01).is_none());
        // Each slice is a file of its own when asked for.
        let kept = dir.join("kept");
        assert_eq!(slices_to_files(&kit, &kept), Ok(16));
        assert_eq!(slices_to_files(&kit, &kept), Ok(16), "again, in another folder");
        let one = read(&kept.join("beat").join("beat 03.wav")).unwrap();
        assert!(one.len().abs_diff(long / 16) < 200 && kept.join("beat-2").is_dir());
        // Markers kept in the file are cuts too.
        use crate::create::cue::Cues;
        crate::create::cue::write(&path, &Cues { marks: vec![long / 4, long / 2], ..Cues::default() }).unwrap();
        let marked = Look::of(&Source::File(path.clone())).unwrap().at_marks((0.0, 1.0));
        assert!(marked.len() == 3 && near(marked[1], (0.25, 0.5)), "{marked:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_long_song_is_cut_in_its_busiest_bars() {
        let dir = folder("song");
        let path = dir.join("song.wav");
        // Forty seconds of a quiet hum, hits only from 16 to 28 s.
        let hits = beat(usize::MAX);
        let rate = RATE as usize;
        write(&path, 40 * rate, |i| {
            (i as f32 * 0.01).sin() * 0.01 + if (16 * rate..28 * rate).contains(&i) { hits(i) } else { 0.0 }
        });
        let (kit, ..) = chop(&path, SENSE).unwrap();
        let (a, b) = kit.span().unwrap();
        assert!(a > 0.37 && b < 0.72 && b - a < 0.35, "{a} to {b}");
        assert!(kit.pads.len() > 8 && kit.pads.len() <= PADS);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn multi_samples_are_found_and_loaded() {
        let dir = folder("multi");
        let (keys, kit) = (dir.join("Keys"), dir.join("Sfz").join("Samples"));
        std::fs::create_dir_all(&keys).unwrap();
        std::fs::create_dir_all(&kit).unwrap();
        for n in ["Keys C3.wav", "Keys C4.wav"] {
            write(&keys.join(n), 1000, |i| (i as f32 * 0.05).sin());
        }
        write(&kit.join("Kick.wav"), 1000, |i| (i as f32 * 0.05).sin());
        let text = "<region> sample=samples\\kick.wav key=36\n<region> sample=gone.wav key=38";
        std::fs::write(dir.join("Sfz").join("Beats.sfz"), text).unwrap();
        std::fs::write(dir.join("broken.sf2"), "RIFF").unwrap();
        let found = find(vec![dir.clone(), dir.clone()]);
        let names: Vec<_> = found.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["Beats.sfz", "broken.sf2", "Keys"]);
        let l = load(&found[0], 0).unwrap();
        assert_eq!((l.regions.len(), l.sounds.len(), l.regions[0].sample), (1, 1, 0), "the one that is there");
        assert_eq!(load(&found[2], 0).unwrap().regions.len(), 2);
        assert_eq!(map(&found[2], 0), [((0, 54), (1, 127)), ((55, 127), (1, 127))]);
        // Laid out by hand, it is the same regions over the same sounds.
        let m = load(&found[2], 0).unwrap().map(&found[2], 0);
        assert_eq!(m.zones[1].source, Source::File(keys.join("Keys C4.wav")));
        assert_eq!((m.zones[1].name.as_str(), m.zones[1].region.root), ("Keys C4", Some(60)));
        assert!(load(&found[1], 0).is_none() && presets(&found[1]).is_empty());
        assert_eq!(presets(&found[2]), ["Keys"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
