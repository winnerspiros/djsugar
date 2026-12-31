//! A project handed to the studio engine: each channel a track, each strip a bus, each pattern's notes the
//! engine's patterns, played offline into a WAV for the decks or the library.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use djsugar_studio as studio;
use studio::automation::{Ease, Lane, Point, Scale};
use studio::fx::{EffectKind, EffectSpec, KeyTap};
use studio::instrument::sampler::knob;
use studio::instrument::wavetable::Sheet;
use studio::instrument::{DRUM_KEYS, DRUM_PARTS, InstrumentSpec, Kind as Inst};
use studio::param::{Desc, ParamId, STRIP_GAIN, STRIP_PAN, Slot, WHEEL, WHEEL_SONG};
use studio::project::{AudioClip, Frozen, Output, SampleRef, Send};

use super::crew::{Crew, Kept};
use super::knobs::{CHANNEL_KNOB, CHANNEL_PAN, CHANNEL_PITCH, CHANNEL_VOLUME, SONG_PITCH, STRIP_DELAY, of_song};
use super::pads::Sounds;
use super::pulse::Click;
use super::rack::SYNTH_GLIDE;
use super::song::fade_ease;
use super::sound::{Edit, Heard, Slicing, hear};
use super::{Channel, Clip, Ear, Follow, Insert, Kind, NOWHERE, Project, STEP, Sound, effect_kind, play, takes};

pub const RATE: u32 = 44_100;
/// What is let ring after the last note, in seconds.
const TAIL: f32 = 1.5;
/// The engine's ticks to one of ours.
pub const TICK: i64 = studio::PPQ / super::PPQ as i64;
/// The engine's ids for the metronome's track and the first of the playlist's audio tracks: out of the way of the
/// project's own, and the same in every build, as what keeps its id sounds on through an edit.
const CLICK: u16 = 1023;
pub(super) const AUDIO: u16 = 900;

/// The engine's track for the audio of the playlist's track `t`.
pub(super) fn audio_id(t: usize) -> u16 {
    AUDIO + (t % usize::from(CLICK - AUDIO)) as u16
}

/// What to play: the whole playlist, one pattern, or what the launcher has laid on its timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Song,
    Pattern(usize),
    Launched,
}

/// The clips played: the song's that are heard, the pattern alone, or the launcher's.
pub fn clips(p: &Project, what: What) -> Vec<Clip> {
    match what {
        What::Song => p.clips.iter().filter(|c| p.plays(c)).cloned().collect(),
        What::Pattern(i) => vec![Clip::new(0, 0, p.patterns[i].ticks() / STEP, Kind::Pattern(i))],
        What::Launched => p.stage.iter().filter(|c| p.plays(c)).cloned().collect(),
    }
}

/// The metronome `how` over `steps` from the engine's step `at`, its bars as the metre lane has them with the song's
/// step `shift` before the engine's: heard as it plays, and counting in.
pub fn click(sp: &mut studio::Project, p: &Project, shift: i64, at: u32, steps: u32, how: &Click) {
    let from = i64::from(at) - shift;
    let pat = sp.add_pattern("Click", ticks(steps), how.notes(p, from, from + i64::from(steps)));
    let mut t = track(CLICK, "Click", studio::TrackSource::Instrument(how.voice().0));
    t.strip.gain_db = how.db;
    t.clips.push(studio::Clip::pattern(ticks(at), ticks(steps), pat));
    sp.tracks.push(t);
}

fn track(id: u16, name: &str, source: studio::TrackSource) -> studio::Track {
    let frozen: Option<Box<Frozen>> = None;
    studio::Track {
        id,
        name: name.to_owned(),
        source,
        clips: Vec::new(),
        figure: Default::default(),
        strip: studio::Strip::default(),
        outputs: Vec::new(),
        frozen,
    }
}

/// The engine's tempo map for the tempo and metre lanes, the song's step `shift` before the engine's.
pub fn tempo_map(p: &Project, shift: i64) -> studio::TempoMap {
    let start = (-shift).max(0) as u32;
    let tick = |s: u32| (i64::from(s) + shift) * i64::from(STEP) * TICK;
    let mut m = studio::TempoMap::new(f64::from(p.bpm_at(start as f32)));
    m.origin = -shift * i64::from(STEP) * TICK;
    m.bar = i64::from(p.bar_start(start) * STEP) * TICK;
    let sig = p.sig_at(start);
    m.set_meter(0, sig.0.into(), sig.1.into());
    // Before the song, the count-in keeps its first tempo.
    if tick(start) > 0 {
        m.set(0, f64::from(p.bpm_at(start as f32)));
    }
    if p.tempo.iter().any(|q| q.0 > start) {
        m.glide(tick(start), f64::from(p.bpm_at(start as f32)));
    }
    for q in p.tempo.iter().filter(|q| q.0 > start) {
        m.glide(tick(q.0), f64::from(q.1));
    }
    for &(s, (beats, unit)) in p.metre.iter().filter(|x| x.0 > start) {
        m.set_meter(tick(s), beats.into(), unit.into());
    }
    m
}

/// The most pieces a sound fitted to a gliding tempo is laid in, and the seconds it may be off the beat in one.
const PIECES: i64 = 48;
const OFF: f64 = 0.006;

/// Clip `c`, fitted to the tempo, in pieces where that changes under it, each to be made as long as its beats are
/// there: so it stays on the beat. A glide is followed a bar at a time, or down to a beat where it is steep; a fade is
/// left whole.
fn in_tempo(c: &Clip, clock: &studio::TempoMap) -> Vec<Clip> {
    let (from, to) = (i64::from(c.at_ticks()) * TICK, i64::from(c.end_ticks()) * TICK);
    let (low, high) = (from + i64::from(c.fades.0 * STEP) * TICK, to - i64::from(c.fades.1 * STEP) * TICK);
    let changes = clock.changes();
    // The glides under it, each from end to end in the song.
    let ends = |i: usize| changes.get(i + 1).map_or(to, |b| b.tick);
    let glides: Vec<(i64, i64)> = (0..changes.len())
        .map(|i| (changes[i].tick, ends(i)))
        .filter(|&(a, b)| b > from.max(a) && a < to && (clock.bpm_at(a) - clock.bpm_at(b - 1)).abs() > 1e-3)
        .collect();
    let gliding: i64 = glides.iter().map(|g| g.1.min(to) - g.0.max(from)).sum();
    let mut lines: Vec<i64> = changes.iter().map(|a| a.tick).chain([from, low, high, to]).collect();
    for (start, end) in glides {
        // At one speed over a glide a sound is furthest off the beat in its middle: an eighth of what is gained.
        let (first, next, beat) = (clock.bpm_at(start), clock.bpm_at(end - 1), studio::PPQ);
        let slow = first.min(next).max(1.0);
        let off = |beats: i64| {
            let gained = (first - next).abs() / slow * (beats * beat) as f64 / (end - start) as f64;
            beats as f64 * 60.0 / slow * gained / 8.0
        };
        let grid = beat * [4, 2].into_iter().find(|&n| off(n) < OFF).unwrap_or(1);
        let grid = grid * (gliding / grid / PIECES + 1);
        lines.extend((1..).map(|k| start + k * grid).take_while(|&t| t < end.min(to)));
    }
    lines.retain(|&t| t == from || t == to || t > from && t < to && t >= low && t <= high);
    lines.sort_unstable();
    lines.dedup();
    // Only where the tempo is another on either side.
    let secs = |a: i64, b: i64| (clock.sample_at(b as f64) - clock.sample_at(a as f64)) / clock.rate();
    let pace = |a: i64, b: i64| (b - a) as f64 / secs(a, b).max(1e-9);
    let (mut rest, mut out, mut last) = (c.clone(), Vec::new(), from);
    for w in lines.windows(2).skip(1) {
        if (pace(last, w[0]) / pace(w[0], w[1]) - 1.0).abs() < 1e-5 {
            continue;
        }
        if let Some((a, b)) = rest.halves((w[0] / TICK) as u32 - rest.at_ticks()) {
            out.push(a);
            (rest, last) = (b, w[0]);
        }
    }
    out.push(rest);
    out
}

fn db(level: f32) -> f32 {
    20.0 * level.max(0.001).log10()
}

/// The knobs of insert `kind`; none for an empty slot.
pub fn insert_descs(kind: u8) -> &'static [Desc] {
    effect_kind(kind).map_or(&[], |k| EffectSpec::new(k.clone()).descs())
}

/// The slot as the engine runs it; an empty one stays in its place as an effect passed by, so a slot is the same
/// number here and there.
pub fn effect(p: &Project, ins: &Insert) -> EffectSpec {
    let plugin = ins.plugin.and_then(|n| p.plugins.get(usize::from(n))).cloned().map(EffectKind::Plugin);
    let kind = plugin.or_else(|| effect_kind(ins.kind).cloned());
    let empty = kind.is_none();
    let mut e = EffectSpec::new(kind.unwrap_or(EffectKind::Width));
    e.params = e.descs().iter().zip(ins.knobs).map(|(d, u)| d.from_unit(u)).collect();
    (e.bypass, e.mix, e.delta) = (ins.off || empty, ins.mix, ins.delta);
    e
}

/// What channel `ch` plays, with its knobs; none for a sample that would not decode. Glide only where a note slides,
/// else the synth is polyphonic. `made` is what a channel that plays from files plays.
fn source(ch: &Channel, slides: bool, made: Option<Inst>) -> Option<studio::TrackSource> {
    let Some(mut spec) = ch.spec() else {
        return Some(match &ch.sound {
            Sound::Plugin(p) => studio::TrackSource::Plugin(p.clone()),
            _ => studio::TrackSource::Audio,
        });
    };
    match &ch.sound {
        Sound::Sample(..) | Sound::Kit(_) | Sound::Multi(..) | Sound::Zones(_) => {
            spec.kind = made?;
            // A slid note carries the one before it over to its key.
            if slides {
                set(&mut spec, knob::VOICES, 1.0);
                if spec.value(knob::GLIDE) == 0.0 {
                    set(&mut spec, knob::GLIDE, 80.0);
                }
            }
        }
        Sound::Synth { .. } if !slides => set(&mut spec, SYNTH_GLIDE, 0.0),
        Sound::Table(_) | Sound::Wave(_) | Sound::Partials(_) | Sound::Grains(_) => spec.kind = made?,
        // A drum's pitch is its part's tuning.
        Sound::Drum(_) if ch.pitch != 0.0 => {
            let part = DRUM_KEYS.iter().position(|k| *k == ch.step_key()).unwrap_or(0);
            let tune = part * (spec.descs().len() / DRUM_PARTS.len()) + 1;
            let d = spec.descs()[tune];
            let v = (spec.value(tune) + ch.pitch).clamp(d.min, d.max);
            set(&mut spec, tune, v);
        }
        // Every note told to glide, an instrument whose own glide is at nothing takes a short one.
        _ if ch.play.glide => {
            if let Some((i, d)) = spec.descs().iter().enumerate().find(|(_, d)| d.name == "Glide")
                && spec.value(i) == d.min
            {
                set(&mut spec, i, if d.max > 1.0 { 80.0 } else { 0.3 });
            }
        }
        _ => {}
    }
    // A slid note glides; a sound without its own glide takes a short one.
    if slides {
        spec.slide();
    }
    Some(studio::TrackSource::Instrument(spec))
}

/// Puts the instrument's knob `i` at `v`, the ones before it where they stand.
fn set(spec: &mut InstrumentSpec, i: usize, v: f32) {
    spec.params = (0..spec.descs().len()).map(|k| if k == i { v } else { spec.value(k) }).collect();
}

fn ticks(steps: u32) -> i64 {
    i64::from(steps * STEP) * TICK
}

/// Sound files longer than this many seconds are stretched a clip at a time.
const LONG: f64 = 60.0;

/// Frame ranges a sample is cut into, and a sample as edited with them.
type Slices = Vec<(usize, usize)>;
type Made = (Arc<studio::Sample>, Slices);

/// Sound files read once and heard once, and their edits made once, kept for the next build. The studio that plays
/// live has a [`Crew`]: what takes long is done beside it, and a build plays what is ready.
#[derive(Debug, Default)]
pub struct Decoded {
    /// None for one that would not decode.
    files: Files,
    heard: HashMap<PathBuf, Heard>,
    edited: Kept<String, Made>,
    /// Audio clips stretched and pitched, by what they are made from.
    clips: Kept<String, Stretch>,
    sounds: Sounds,
    crew: Option<Crew<Got>>,
    build: u64,
    /// Drawn wavetables as the studio reads them.
    drawn: Vec<(Arc<Sheet>, Arc<studio::Sample>)>,
    /// A file is there that was not at the last build.
    anew: bool,
}

/// Drawn wavetables kept, the last used last.
const DRAWN: usize = 32;

type Files = Kept<PathBuf, Option<Arc<studio::Sample>>>;

/// The seconds up to which a sound is read and edited where it is asked for: a hit takes less than a frame.
const SHORT: f64 = 12.0;
/// The frames of sounds out of use that are kept, about a minute and a half, for an undo or a step back.
const IDLE: usize = 4_000_000;

/// What the crew brings back.
#[derive(Debug)]
enum Got {
    File(PathBuf, Option<Arc<studio::Sample>>),
    Multi(PathBuf, u16, Option<Arc<super::pads::Loaded>>),
    Heard(PathBuf, Heard),
    Edited(String, Made),
    Stretch(String, Stretch),
}

/// Part of a file, `from` to `to` of its frames as it is played, at another speed and pitch.
#[derive(Clone, Debug)]
struct Stretch {
    path: PathBuf,
    speed: f64,
    pitch: f32,
    reverse: bool,
    from: usize,
    to: usize,
    made: Arc<studio::Sample>,
}

impl Stretch {
    fn make(raw: &studio::Sample, mut s: Stretch, whole: bool) -> Stretch {
        let n = raw.len();
        let cut = (!whole).then(|| match s.reverse {
            true => raw.trimmed(n.saturating_sub(s.to), n.saturating_sub(s.from)),
            false => raw.trimmed(s.from, s.to),
        });
        s.made = Arc::new(cut.as_ref().unwrap_or(raw).stretched(1.0 / s.speed, s.pitch));
        s
    }
}

/// The sound file at `path`, read once: here when it is short or there is no crew, else by the crew, none until then.
fn raw(files: &mut Files, crew: &mut Option<Crew<Got>>, build: u64, path: &Path) -> Option<Arc<studio::Sample>> {
    if let Some(s) = files.get(path, build) {
        return s.clone();
    }
    if let Some(crew) = crew {
        let key = format!("read {}", path.display());
        if crew.waits(&key) {
            return None;
        }
        if sugar_decode::seconds(path).is_some_and(|s| s > SHORT) {
            let file = path.to_owned();
            crew.want(&key, move || {
                let s = super::pads::read(&file).map(Arc::new);
                Got::File(file, s)
            });
            return None;
        }
    }
    let s = super::pads::read(path).map(Arc::new);
    files.put(path.to_owned(), s.clone(), build);
    s
}

impl Decoded {
    /// For the studio that plays live: a build never waits for a long sound.
    pub fn live() -> Self {
        Decoded { crew: Crew::new("create-sounds"), ..Decoded::default() }
    }

    /// Takes in a sound file already read, and a multi-sample already loaded, so the next build finds them.
    pub fn keep(&mut self, path: &Path, s: Arc<studio::Sample>) {
        self.files.put(path.to_owned(), Some(s), self.build);
    }

    pub fn keep_multi(&mut self, path: &Path, n: u16, loaded: Option<Arc<super::pads::Loaded>>) {
        self.sounds.keep(path, n, loaded);
    }

    /// The file at `path`, which could not be read, is there now: it is read again and the next build made for it.
    pub fn again(&mut self, path: &Path) {
        self.files.forget(path);
        self.heard.remove(path);
        self.anew = true;
    }

    /// Takes in what the crew has done since the last look; true when a build would find more than the last did.
    pub fn collect(&mut self) -> bool {
        let Some((got, again)) = self.crew.as_mut().map(Crew::collect) else { return false };
        let new = !got.is_empty();
        for g in got {
            match g {
                Got::File(path, s) => self.files.put(path, s, self.build),
                Got::Multi(path, n, s) => self.sounds.keep(&path, n, s),
                Got::Heard(path, h) => _ = self.heard.insert(path, h),
                Got::Edited(key, made) => self.edited.put(key, made, self.build),
                Got::Stretch(key, s) => self.clips.put(key, s, self.build),
            }
        }
        new || again || std::mem::take(&mut self.anew)
    }

    /// A drawn wavetable's cycles as a sample, the same one while it is not drawn on.
    fn drawn(&mut self, w: &Arc<Sheet>) -> Arc<studio::Sample> {
        let kept = self.drawn.iter().position(|d| d.0 == *w).map(|i| self.drawn.remove(i));
        let one = kept.unwrap_or_else(|| (w.clone(), Arc::new(w.sample(48_000.0))));
        let sample = one.1.clone();
        self.drawn.push(one);
        let over = self.drawn.len().saturating_sub(DRAWN);
        self.drawn.drain(..over);
        sample
    }

    /// Whether sounds are still being made ready.
    pub fn busy(&self) -> bool {
        self.crew.as_ref().is_some_and(Crew::busy)
    }

    /// A build is over: what it did without is asked for, and what has gone out of use is let go.
    fn settle(&mut self) {
        let Some(crew) = &mut self.crew else { return };
        crew.settle();
        self.files.tidy(self.build, IDLE, |s| s.as_ref().map_or(0, |s| s.len()));
        self.edited.tidy(self.build, IDLE, |m| m.0.len());
        self.clips.tidy(self.build, IDLE, |s| s.made.len());
        self.build += 1;
    }

    fn raw(&mut self, path: &Path) -> Option<Arc<studio::Sample>> {
        raw(&mut self.files, &mut self.crew, self.build, path)
    }

    /// The multi-sample at `path`, loaded once.
    fn multi(
        &mut self,
        path: &Path,
        n: u16,
        sp: &mut studio::Project,
        bank: &mut studio::Bank,
    ) -> Option<Vec<studio::instrument::Region>> {
        if let Some(crew) = self.crew.as_mut().filter(|_| !self.sounds.has(path, n)) {
            let file = path.to_owned();
            crew.want(&format!("multi {n} {}", path.display()), move || {
                let made = super::pads::load(&file, n).map(Arc::new);
                Got::Multi(file, n, made)
            });
            return None;
        }
        self.sounds.multi(path, n, sp, bank)
    }

    /// The tempo and key of `path`, listened to once; none while the crew listens.
    fn hear(&mut self, path: &Path, raw: &Arc<studio::Sample>) -> Option<Heard> {
        if let Some(h) = self.heard.get(path) {
            return Some(*h);
        }
        if let Some(crew) = &mut self.crew {
            let (file, raw) = (path.to_owned(), raw.clone());
            crew.want(&format!("hear {}", path.display()), move || Got::Heard(file, hear(&raw)));
            return None;
        }
        let h = hear(raw);
        self.heard.insert(path.to_owned(), h);
        Some(h)
    }

    /// The tempo clip `c` is fitted by: its own, or the one heard in its sound. None when it is not, or fills its clip.
    fn fitted_by(&mut self, c: &Clip) -> Option<f32> {
        let Kind::Audio(path) = &c.kind else { return None };
        if !c.fit || c.tempo > 0.0 {
            return c.fit.then_some(c.tempo);
        }
        let raw = self.raw(path)?;
        self.hear(path, &raw)?.bpm.map(|b| b as f32)
    }

    /// `path` as `edit` makes it for a song at (bpm, root, minor), with its slices; `key` names the result. A long
    /// one the crew is still at plays as it was recorded.
    fn get(&mut self, path: &Path, edit: &Edit, key: &str, song: (f64, u8, bool)) -> Option<Made> {
        let raw = self.raw(path)?;
        if edit.is_plain() {
            return Some((raw, Vec::new()));
        }
        if let Some(done) = self.edited.get(key, self.build) {
            return Some(done.clone());
        }
        let long = raw.len() as f64 > SHORT * f64::from(raw.rate);
        let known = self.heard.get(path).copied();
        let (file, edit) = (path.to_owned(), *edit);
        let make = move |raw: &studio::Sample| {
            let listens = edit.fit_tempo || edit.fit_key || edit.slicing == Slicing::Beats;
            let heard = if listens { known.unwrap_or_else(|| hear(raw)) } else { Heard::default() };
            let (s, mut slices) = edit.apply(raw, heard, song.0, song.1, song.2);
            if edit.slicing == Slicing::Marks {
                slices = edit.marked(&super::cue::read(&file), raw.len(), s.len());
            }
            (Arc::new(s), slices)
        };
        if let Some(crew) = self.crew.as_mut().filter(|_| long) {
            let (name, whole) = (key.to_owned(), raw.clone());
            crew.want(&format!("edit {key}"), move || Got::Edited(name, make(&whole)));
            return (edit.slicing == Slicing::Whole).then_some((raw, Vec::new()));
        }
        let done = make(&raw);
        self.edited.put(key.to_owned(), done.clone(), self.build);
        Some(done)
    }

    /// The sound clip `c` of `path` plays from `before` seconds in for `len`, `bpm` the tempo there, and how: its own,
    /// maybe sped up as a record, else stretched and pitched, of a `piece` no more than it plays. While the crew
    /// stretches it, it plays in time as a record sped up, or at the pitch it last had.
    fn clip(
        &mut self,
        c: &Clip,
        path: &Path,
        bpm: f64,
        (before, len): (f64, f64),
        piece: bool,
    ) -> Option<(Arc<studio::Sample>, AudioClip)> {
        let raw = self.raw(path)?;
        let rate = f64::from(raw.rate);
        let mut a = AudioClip { reverse: c.reverse, ..AudioClip::new(0) };
        let mut speed = f64::from(c.speed.clamp(0.25, 4.0));
        if c.fit && !raw.is_empty() {
            // At its own tempo's share of the song's, or else to fill the clip.
            let own = if c.tempo > 0.0 { Some(Some(f64::from(c.tempo))) } else { self.hear(path, &raw).map(|h| h.bpm) };
            let fill = || raw.len() as f64 / rate / (before + len).max(0.01);
            speed *= own.map_or(1.0, |own| own.map_or_else(fill, |b| bpm / b));
        }
        let speed = speed.clamp(0.05, 20.0);
        let tune = 12.0 * speed.log2();
        if (tune - f64::from(c.pitch)).abs() < 1e-3 {
            (a.tune, a.offset) = (c.pitch, (before * speed * rate) as u64);
            return Some((raw, a));
        }
        // A long file is stretched only where the clip plays it; what was made for more of the clip serves the rest
        // of it, so playing from further on stretches nothing again.
        let (from, to) = ((before * speed * rate) as usize, ((before + len) * speed * rate).ceil() as usize);
        let whole = !piece && raw.len() as f64 <= LONG * rate;
        let (first, last) = if whole { (0, usize::MAX) } else { (from, to) };
        let build = self.build;
        let part = |s: &Stretch| {
            // The rounding of a cut clip's seconds is a frame or two.
            s.path == path && s.speed == speed && s.from <= first + 4 && s.to >= last.saturating_sub(4)
        };
        let fits = |s: &Stretch| part(s) && s.pitch == c.pitch && (whole || s.reverse == c.reverse);
        let place = |s: &Stretch| ((from.saturating_sub(s.from)) as f64 / speed) as u64;
        if let Some(s) = self.clips.find(build, fits) {
            a.offset = place(s);
            return Some((s.made.clone(), a));
        }
        let key = format!("{}|{speed}|{}|{}|{first}|{last}", path.display(), c.pitch, c.reverse && !whole);
        let blank = Arc::new(studio::Sample::stereo(raw.rate, Vec::new(), Vec::new()));
        let plan = Stretch {
            path: path.to_owned(),
            speed,
            pitch: c.pitch,
            reverse: c.reverse,
            from: first,
            to: last,
            made: blank,
        };
        if let Some(crew) = &mut self.crew {
            let (name, file) = (key.clone(), raw.clone());
            crew.want(&key, move || Got::Stretch(name, Stretch::make(&file, plan, whole)));
            let same_time = |s: &Stretch| part(s) && (whole || s.reverse == c.reverse);
            if let Some(s) = self.clips.find(build, same_time) {
                a.offset = place(s);
                return Some((s.made.clone(), a));
            }
            (a.tune, a.offset) = (tune as f32, from as u64);
            return Some((raw, a));
        }
        let made = Stretch::make(&raw, plan, whole);
        a.offset = place(&made);
        let sound = made.made.clone();
        self.clips.put(key, made, build);
        Some((sound, a))
    }
}

/// The engine's project and the sounds it names, with each channel's track and each strip's id.
#[derive(Debug)]
pub struct Built {
    pub project: studio::Project,
    pub bank: studio::Bank,
    /// By channel; None for a sample that would not decode.
    pub tracks: Vec<Option<u16>>,
    pub strips: Vec<u16>,
    /// How long a step of each channel sounds, where that is as long as its sample.
    pub rings: Vec<Option<i64>>,
}

/// The engine's knob for the project's knob `id`, and its value there at `place` (0 to 1): what to send while it is
/// turned. None for one that takes a rebuild: a channel's or the song's pitch, the tempo, or a knob that is not there.
pub fn engine_knob(
    p: &Project,
    tracks: &[Option<u16>],
    strips: &[u16],
    id: ParamId,
    place: f32,
) -> Option<(ParamId, f32)> {
    let (to, scale, value) = aimed(p, tracks, strips, id)?;
    let v = value(place);
    Some((to, if scale == Scale::Level { db(v) } else { v }))
}

/// The shape's knob for how many voices it has.
const VOICES: u8 = studio::instrument::shape::at::VOICES as u8;

/// Reads a place on a knob as a value for the engine.
type Reads = Box<dyn Fn(f32) -> f32>;

fn aimed(p: &Project, tracks: &[Option<u16>], strips: &[u16], id: ParamId) -> Option<(ParamId, Scale, Reads)> {
    let knob = p.knob(id).filter(|_| !of_song(id))?;
    let n = usize::from(id.strip);
    let to = match (id.slot, id.index) {
        (Slot::Source, CHANNEL_PITCH) | (Slot::Strip, STRIP_DELAY) => return None,
        // How many voices there are is settled as they are made.
        (Slot::Shape, VOICES) => return None,
        (Slot::Shape, _) => ParamId { strip: tracks.get(n).copied().flatten()?, ..id },
        (Slot::Source, k) => {
            let track = tracks.get(n).copied().flatten()?;
            match k {
                CHANNEL_VOLUME => ParamId::new(track, Slot::Strip, STRIP_GAIN),
                CHANNEL_PAN => ParamId::new(track, Slot::Strip, STRIP_PAN),
                k => ParamId::new(track, Slot::Source, k - CHANNEL_KNOB),
            }
        }
        _ => ParamId { strip: *strips.get(n)?, ..id },
    };
    Some((to, knob.scale, Box::new(move |place| knob.value(place))))
}

/// What a line of the song turns in the engine for knob `id`. A pitch is a wheel over notes laid out at the knob's own:
/// the channel's, or one for each channel the song's pitch moves.
fn ridden(p: &Project, tracks: &[Option<u16>], strips: &[u16], id: ParamId) -> Vec<(ParamId, Scale, Reads)> {
    let wheel = |n: usize, index: u8, own: f32| {
        let (track, knob) = (tracks.get(n).copied().flatten()?, p.knob(id)?);
        let read: Reads = Box::new(move |place| knob.value(place) - own);
        Some((ParamId::new(track, Slot::Source, index), knob.scale, read))
    };
    if id == SONG_PITCH {
        let tunes = p.channels.iter().enumerate().filter(|(_, c)| c.pitched());
        return tunes.filter_map(|(n, _)| wheel(n, WHEEL_SONG, p.pitch)).collect();
    }
    if (id.slot, id.index) == (Slot::Source, CHANNEL_PITCH) {
        let n = usize::from(id.strip);
        return p.channels.get(n).and_then(|c| wheel(n, WHEEL, c.pitch)).into_iter().collect();
    }
    aimed(p, tracks, strips, id).into_iter().collect()
}

/// The engine's project for `clips`, the song's step `shift` before the engine's, reading sound files not yet in
/// `decoded`. The clips are placed where the engine plays them.
pub fn to_studio(p: &Project, clips: &[Clip], shift: i64, decoded: &mut Decoded) -> Built {
    let mut sp = studio::Project::new(&p.name);
    sp.tempo = tempo_map(p, shift);
    sp.compensate = p.compensate;
    let mut bank = studio::Bank::default();
    let (bpm, root) = (f64::from(p.bpm), p.root % 12);
    let minor = super::SCALES[p.scale.min(super::SCALES.len() - 1)].1.contains(&3);
    let mut files: HashMap<String, Option<(u32, Slices)>> = HashMap::new();
    let mut sample =
        |sp: &mut studio::Project, bank: &mut studio::Bank, decoded: &mut Decoded, path: &Path, edit: &Edit| {
            let key = format!("{}|{}|{bpm}|{root}|{minor}", path.display(), edit.key());
            files
                .entry(key.clone())
                .or_insert_with(|| {
                    let (got, slices) = decoded.get(path, edit, &key, (bpm, root, minor))?;
                    Some((put(sp, bank, path, got), slices))
                })
                .clone()
        };
    let (tracks_of, strips) = p.engine_ids();
    // Strips past the master are buses.
    for (s, &id) in p.strips.iter().zip(&strips).skip(1) {
        sp.buses.push(studio::Bus { id, name: s.name.clone(), strip: studio::Strip::default() });
    }
    // The recordings slots play through, by strip and slot.
    let mut space = |ins: &Insert| {
        let path = p.impulses.get(usize::from(ins.impulse?))?;
        Some(put(&mut sp, &mut bank, path, decoded.raw(path)?))
    };
    let spaces: Vec<Vec<Option<u32>>> = p.strips.iter().map(|s| s.inserts.iter().map(&mut space).collect()).collect();
    for (i, st) in p.strips.iter().enumerate() {
        let Some(s) = sp.strip_mut(strips[i]) else { continue };
        (s.trim_db, s.gain_db, s.pan, s.width) = (st.trim, db(st.volume), st.pan, st.width);
        (s.flip, s.swap, s.mute, s.fx_off) = (st.flip, st.swap, st.mute, st.fx_off);
        // The master alone is all there is.
        s.solo = st.solo && i > 0;
        s.delay_ms = st.delay;
        let used = st.inserts.iter().rposition(|x| !x.is_empty()).map_or(0, |k| k + 1);
        s.inserts = st.inserts[..used]
            .iter()
            .zip(&spaces[i])
            .map(|(x, &impulse)| EffectSpec { impulse, ..effect(p, x) })
            .collect();
        // One that would come back to itself stays in its place, silent, so the others keep their numbers.
        s.sends = (st.sends.iter())
            .map(|x| match p.can_route(i, x.to) {
                true => Send { bus: strips[x.to], level_db: db(x.level), pre_fader: x.pre },
                false => Send { bus: 0, level_db: SILENCE, pre_fader: false },
            })
            .collect();
        s.output = match st.output {
            NOWHERE => Output::None,
            to if to > 0 && p.can_route(i, to) => Output::Bus(strips[to]),
            _ => Output::Master,
        };
    }
    let into =
        |strip: usize| if strip == 0 { Output::Master } else { Output::Bus(strips[strip.min(strips.len() - 1)]) };
    let whole: Vec<u32> = p.patterns.iter().map(|q| q.ticks() / STEP).collect();
    let mut tracks = vec![None; p.channels.len()];
    let mut rings = vec![None; p.channels.len()];
    for (ci, ch) in p.channels.iter().enumerate() {
        let file = match &ch.sound {
            Sound::Sample(path, edit) => sample(&mut sp, &mut bank, decoded, path, edit),
            _ => None,
        };
        let regions = match &ch.sound {
            Sound::Kit(kit) => {
                let Decoded { files, sounds, crew, build, .. } = &mut *decoded;
                Some(sounds.kit(kit, &mut sp, &mut bank, |f| raw(files, crew, *build, f)))
            }
            Sound::Zones(map) => {
                let Decoded { files, sounds, crew, build, .. } = &mut *decoded;
                Some(sounds.zones(map, &mut sp, &mut bank, |f| raw(files, crew, *build, f)))
            }
            Sound::Multi(path, n) => decoded.multi(path, *n, &mut sp, &mut bank),
            _ => None,
        };
        // A step plays a sample whole, or its first slice.
        let ring = file.as_ref().and_then(|(id, slices)| {
            let s = bank.get(*id)?;
            let frames = slices.first().map_or(s.len(), |x| x.1 - x.0);
            Some((frames as f64 / f64::from(s.rate) * bpm / 60.0 * studio::PPQ as f64).ceil() as i64)
        });
        rings[ci] = ring;
        // Its own notes and those of the channels it is layered under.
        let from = (0..p.channels.len()).filter(|&c| match c == ci {
            true => ch.sounds(),
            false => p.channels[c].layers.contains(&ci) && !p.channels[c].mute,
        });
        let from: Vec<usize> = from.collect();
        let slid = |pat: &super::Pattern| from.iter().any(|&c| pat.notes[c].iter().any(|n| n.slide));
        let slides = ch.play.glide || ch.play.slides() || p.patterns.iter().any(slid);
        let made = match (&ch.sound, file) {
            (Sound::Table(path), _) => {
                (decoded.raw(path)).map(|s| Inst::Deep { table: Some(put(&mut sp, &mut bank, path, s)) })
            }
            (Sound::Wave(w), _) => {
                let id = put_as(&mut sp, &mut bank, &ch.name, None, decoded.drawn(w));
                Some(Inst::Deep { table: Some(id) })
            }
            (Sound::Partials(path), _) => {
                (decoded.raw(path)).map(|s| Inst::Partials { image: Some(put(&mut sp, &mut bank, path, s)) })
            }
            (Sound::Grains(path), _) => {
                (decoded.raw(path)).map(|s| Inst::Grains { sample: Some(put(&mut sp, &mut bank, path, s)) })
            }
            (_, Some((sample, slices))) => Some(Inst::Sampler { sample, slices }),
            _ => regions.map(|regions| Inst::Zones { regions }),
        };
        let Some(source) = source(ch, slides, made) else { continue };
        let id = tracks_of[ci];
        tracks[ci] = Some(id);
        let mut t = track(id, &ch.name, source);
        t.figure = play::live_figure(p, ci);
        (t.strip.gain_db, t.strip.pan, t.strip.mute) = (db(ch.volume), ch.pan, ch.mute);
        // Heard alone, a channel is heard with those that play its notes for it.
        let over = p.channels.iter().any(|o| o.solo && o.layers.contains(&ci));
        t.strip.output = into(ch.strip);
        let voice = play::Voice::new(p, ci, ring);
        let to = |&o: &usize| strips.get(o).copied().unwrap_or(0);
        t.outputs = match &ch.sound {
            Sound::Kit(kit) => kit.strips().iter().map(to).collect(),
            _ => ch.outputs.iter().map(to).collect(),
        };
        // Its strip heard alone lets in what goes there; heard alone itself, all it plays is in, wherever it goes.
        t.strip.solo = ch.solo || over;
        let mut made: HashMap<usize, Vec<u32>> = HashMap::new();
        for c in clips.iter().filter(|c| !c.mute) {
            let Kind::Pattern(pi) = c.kind else { continue };
            let Some(pat) = p.patterns.get(pi) else { continue };
            let ids = made.entry(pi).or_insert_with(|| {
                let used = from.iter().filter(|&&c| !pat.is_empty(c));
                let parts = used.map(|&c| play::notes(p, pat, whole[pi], c, voice));
                parts.map(|(notes, len)| sp.add_pattern(&pat.name, len, notes)).collect()
            });
            for &id in ids.iter() {
                let body = studio::ClipBody::Pattern { id, offset: fine(c.offset_ticks()) };
                t.clips.push(studio::Clip::new(fine(c.at_ticks()), fine(c.len_ticks()), body));
            }
        }
        sp.tracks.push(t);
    }
    // Audio clips on a track of their own for each of the playlist's, into its strip.
    let clock = sp.tempo.clone();
    let seconds = |tick: i64| clock.sample_at(tick as f64) / clock.rate();
    let mut laid: Vec<(Clip, bool, bool)> = Vec::new();
    for c in clips.iter().filter(|c| !c.mute && matches!(c.kind, Kind::Audio(_))) {
        let pieces = match decoded.fitted_by(c) {
            Some(tempo) => in_tempo(&Clip { tempo, ..c.clone() }, &clock),
            None => vec![c.clone()],
        };
        let last = pieces.len() - 1;
        laid.extend(pieces.into_iter().enumerate().map(|(k, c)| (c, k > 0, k < last)));
    }
    for (c, from_one, to_one) in &laid {
        let Kind::Audio(path) = &c.kind else { continue };
        let (at, len, offset) = (fine(c.at_ticks()), fine(c.len_ticks()), fine(c.offset_ticks()));
        // A fitted sound goes by its beats: over a glide by as many as there are in the time it has. At one tempo it is
        // that to the last digit wherever it lies, so what was stretched for one place serves the next.
        let (now, beats) = (clock.bpm_at(at), len as f64 / studio::PPQ as f64);
        let over = (beats * 60.0 / (seconds(at + len) - seconds(at)).max(1e-6) * 1e4).round() / 1e4;
        let bpm = if c.fit && (over / now - 1.0).abs() > 2e-6 { over } else { now };
        // As much into it as has been played, where the clip is the rest of one cut; else, and where it is fitted to
        // the tempo so that a beat of it is a beat of the song, by the tempo here.
        let before = match offset <= at && !c.fit {
            true => seconds(at) - seconds(at - offset),
            false => offset as f64 / studio::PPQ as f64 * 60.0 / bpm,
        };
        // Where a comp goes from one take to the next, or a fitted sound to its next tempo, the one plays on under
        // the start of the other.
        let cross = (takes::CROSS * bpm / 60.0 * studio::PPQ as f64) as i64;
        let audio = || clips.iter().filter(|c| !c.mute);
        let goes_on = *to_one || audio().any(|b| takes::seam(c, b));
        let came = *from_one || audio().any(|b| takes::seam(b, c));
        let len = if goes_on { len + cross } else { len };
        let Some((s, a)) = decoded.clip(c, path, bpm, (before, seconds(at + len) - seconds(at)), *from_one || *to_one)
        else {
            continue;
        };
        let ease = fade_ease(c.curve);
        let line = (cross, Ease::LINE);
        let a = AudioClip {
            sample: put(&mut sp, &mut bank, path, s),
            gain_db: db(c.gain),
            pan: c.clip_pan,
            fade_in: if came { line } else { (ticks(c.fades.0), ease) },
            fade_out: if goes_on { line } else { (ticks(c.fades.1), ease) },
            ..a
        };
        let id = audio_id(c.track);
        if sp.track(id).is_none() {
            let to = p.track(c.track);
            let mut t = track(id, "Audio", studio::TrackSource::Audio);
            t.strip.output = into(to.strip);
            sp.tracks.push(t);
        }
        if let Some(t) = sp.track_mut(id) {
            t.clips.push(studio::Clip::new(at, len, studio::ClipBody::Audio(a)));
        }
    }
    // An effect listens to its key's track, known only now, and so does a knob that follows one.
    let ear = |e: Ear| {
        Some(match e {
            Ear::Channel(c) => (tracks.get(c).copied().flatten()?, KeyTap::PreFx),
            Ear::Strip(s) => (*strips.get(s)?, KeyTap::PostFader),
        })
    };
    for (i, (st, &id)) in p.strips.iter().zip(&strips).enumerate() {
        let follows = |f: &Follow| {
            let (from, tap) = ear(f.from)?;
            let knob = |place| engine_knob(p, &tracks, &strips, ParamId::new(i as u16, f.slot, f.index), place);
            let ((to, low), (_, high)) = (knob(f.low)?, knob(f.high)?);
            Some(studio::project::Follower {
                tap,
                quiet_db: f.quiet,
                loud_db: f.loud,
                attack_ms: f.attack,
                release_ms: f.release,
                formula: f.formula.clone(),
                abc: f.abc,
                ..studio::project::Follower::new(from, to.slot, to.index, (low, high))
            })
        };
        let followers = st.followers.iter().filter_map(follows).collect();
        let Some(s) = sp.strip_mut(id) else { continue };
        s.followers = followers;
        for (e, ins) in s.inserts.iter_mut().zip(&st.inserts) {
            if let Some((from, tap)) = ins.key.and_then(ear) {
                (e.sidechain, e.key_tap) = (Some(from), tap);
            }
        }
    }
    for c in clips.iter().filter(|c| !c.mute) {
        let Kind::Automation { param, points } = &c.kind else { continue };
        let (at, len) = (fine(c.at_ticks()), fine(c.len_ticks()) as f64);
        let tick = |share: f32| at + (f64::from(share) * len) as i64;
        for (to, scale, value) in ridden(p, &tracks, &strips, *param) {
            let mut lane = Lane::new(to);
            lane.scale = scale;
            let point = |q: &super::Point| Point { ease: q.ease, ..Point::new(tick(q.at), value(q.level)) };
            lane.points = points.iter().map(point).collect();
            if let Some(s) = sp.strip_mut(to.strip) {
                s.automation.push(lane);
            }
        }
    }
    decoded.settle();
    Built { project: sp, bank, tracks, strips, rings }
}

/// The studio at `rate`, with the helper its plugins run in. A render's threads stay behind the decks' sound.
pub fn setup(rate: f32) -> studio::Setup {
    studio::Setup {
        plugin_helper: djsugar_engine::plugin_helper(),
        helper_start: Some(djsugar_engine::background::lower_priority),
        ..studio::Setup::new(rate)
    }
}

/// Below any fader: the engine takes it as nothing at all.
const SILENCE: f32 = -60.0;

/// `s` in the bank under an id of its own, the one it has when it is there already.
pub(super) fn put(sp: &mut studio::Project, bank: &mut studio::Bank, path: &Path, s: Arc<studio::Sample>) -> u32 {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    put_as(sp, bank, &name, Some(path), s)
}

/// [`put`] for a sound called `name`, which may have no file.
fn put_as(
    sp: &mut studio::Project,
    bank: &mut studio::Bank,
    name: &str,
    path: Option<&Path>,
    s: Arc<studio::Sample>,
) -> u32 {
    let there = sp.samples.iter().find(|r| bank.get(r.id).is_some_and(|x| Arc::ptr_eq(x, &s)));
    if let Some(r) = there {
        return r.id;
    }
    let id = bank.free_id();
    bank.put(id, s);
    sp.samples.push(SampleRef { id, name: name.to_owned(), path: path.map(Path::to_owned) });
    id
}

/// Create's ticks in the engine's.
fn fine(ticks: u32) -> i64 {
    i64::from(ticks) * TICK
}

/// The project played into interleaved stereo at `rate`.
pub fn render(p: &Project, what: What, rate: u32) -> Vec<f32> {
    let clips = clips(p, what);
    let end = clips.iter().map(Clip::end_ticks).max().unwrap_or(0);
    let b = to_studio(p, &clips, 0, &mut Decoded::default());
    let setup = setup(rate as f32);
    let out = studio::render(&b.project, &b.bank, &setup, studio::Target::Master, (0, fine(end)), TAIL);
    out.left.iter().zip(&out.right).flat_map(|(l, r)| [*l, *r]).collect()
}

/// The song from one step to another as strip `strip` puts it out, after its effects, fader and pan (0 the master).
pub fn bounce(p: &Project, strip: usize, (from, to): (u32, u32), rate: u32) -> studio::Sample {
    let clips = clips(p, What::Song);
    let b = to_studio(p, &clips, 0, &mut Decoded::default());
    let target = match b.strips.get(strip) {
        Some(&id) if strip > 0 => studio::Target::Stem(id),
        _ => studio::Target::Master,
    };
    studio::render(&b.project, &b.bank, &setup(rate as f32), target, (ticks(from), ticks(to)), 0.0)
}

pub use djsugar_engine::audio_out::AudioFormat as Format;

/// A file name in `dir` from `name` that is not taken yet.
pub fn free(dir: &Path, name: &str, ext: &str) -> PathBuf {
    let base = crate::sounds::free(dir, name).with_extension("");
    let mut path = base.with_extension(ext);
    let mut n = 2;
    while path.exists() {
        path = PathBuf::from(format!("{}-{n}.{ext}", base.display()));
        n += 1;
    }
    path
}

/// Interleaved stereo `frames` at `rate` written in `dir` as `format`, named `name`; its file.
pub fn keep(dir: &Path, name: &str, format: Format, rate: u32, frames: &[f32]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = free(dir, name, format.extension());
    djsugar_engine::audio_out::write_file(&path, format, rate, frames)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::super::{Note, Play, Point as At, SendTo, Track};
    use super::*;
    use crate::create::TEMPO;
    use studio::instrument::presets::PRESETS;

    fn built(p: &Project) -> Built {
        to_studio(p, &clips(p, What::Song), 0, &mut Decoded::default())
    }

    /// A file of a test, gone with it.
    struct Lent(PathBuf);

    impl Drop for Lent {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// `secs` of a tone in a file of its own.
    fn tone(name: &str, secs: u32) -> Lent {
        let path = std::env::temp_dir().join(format!("create-crew-{}-{name}", std::process::id()));
        let flat: Vec<f32> = (0..secs * RATE).flat_map(|i| [(i as f32 * 0.05).sin() * 0.5; 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, RATE, &flat)).unwrap();
        Lent(path)
    }

    fn audio(b: &Built) -> Option<(AudioClip, usize)> {
        let t = b.project.tracks.iter().find(|t| t.name == "Audio")?;
        let studio::ClipBody::Audio(a) = t.clips[0].body else { return None };
        Some((a, b.bank.get(a.sample)?.len()))
    }

    /// Builds as [`crate::create::live::Live`] does until nothing is on its way; gives the last build.
    fn settled(p: &Project, d: &mut Decoded) -> Built {
        let mut b = to_studio(p, &p.clips, 0, d);
        while d.busy() {
            if d.collect() {
                b = to_studio(p, &p.clips, 0, d);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        b
    }

    #[test]
    fn a_long_song_never_holds_a_live_build_and_plays_in_time_until_it_is_stretched() {
        let file = tone("Long.wav", 16);
        let mut p = Project { bpm: 120.0, clips: Vec::new(), ..Project::default() };
        p.clips.push(Clip { fit: true, tempo: 100.0, offset: 8, ..Clip::new(0, 0, 64, Kind::Audio(file.0.clone())) });
        let mut d = Decoded::live();
        assert!(audio(&to_studio(&p, &p.clips, 0, &mut d)).is_none() && d.busy(), "the build goes on without it");
        while !d.collect() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        // Read but not yet stretched: a record sped up, from the same place in the song.
        let (a, frames) = audio(&to_studio(&p, &p.clips, 0, &mut d)).expect("it plays now");
        assert_eq!(frames, 16 * RATE as usize);
        assert!((a.tune - 12.0 * 1.2f32.log2()).abs() < 1e-3 && a.offset == u64::from(RATE) * 12 / 10, "{a:?}");
        let (live, plain) = (settled(&p, &mut d), to_studio(&p, &p.clips, 0, &mut Decoded::default()));
        let (done, want) = (audio(&live).unwrap(), audio(&plain).unwrap());
        assert_eq!((done.0.tune, done.0.offset, done.1), (0.0, want.0.offset, want.1), "then as an export has it");
        // Turned through many speeds, only what is at work and the last are made; from further on, nothing is.
        for k in 0..40u16 {
            p.clips[0].speed = 1.0 + f32::from(k) * 0.01;
            to_studio(&p, &p.clips, 0, &mut d);
        }
        settled(&p, &mut d);
        assert!(d.clips.len() <= 4, "{} made", d.clips.len());
        let made = d.clips.len();
        let rest = p.clips[0].halves(16 * STEP).unwrap().1;
        to_studio(&p, &[rest], 0, &mut d);
        assert!(!d.busy() && d.clips.len() == made, "played from further on");
    }

    #[test]
    fn the_first_beat_sounds_and_lasts_its_bar() {
        let p = Project::default();
        let out = render(&p, What::Song, RATE);
        let bar = (f64::from(RATE) * p.seconds_per_step() * 16.0) as usize;
        let frames = out.len() / 2;
        assert!(frames.abs_diff(bar + (TAIL * RATE as f32) as usize) < 4, "{frames} frames");
        let peak = out[..8000].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.01, "the kick on the one is heard: {peak}");
    }

    #[test]
    fn a_song_played_from_inside_a_bar_knows_its_own_beat_and_bar() {
        let p = Project::default();
        // From the 26th step, two into its third beat, with no count-in and with a bar of one.
        for (shift, start) in [(-26i64, 26i64), (16 - 26, 10)] {
            let m = tempo_map(&p, shift);
            let step = i64::from(STEP) * TICK;
            assert_eq!((m.origin, m.bar), (start * step, start / 16 * 16 * step), "{shift}");
        }
        assert_eq!((tempo_map(&p, 16).origin, tempo_map(&p, 16).bar), (-16 * i64::from(STEP) * TICK, 0));
    }

    #[test]
    fn a_muted_beat_is_silent() {
        let mut p = Project::default();
        for c in &mut p.channels {
            c.mute = true;
        }
        // The engine eases a mute in over its first milliseconds; after that nothing is heard.
        let out = render(&p, What::Pattern(0), RATE);
        assert!(out[RATE as usize / 5..].iter().all(|s| s.abs() < 1e-4));
    }

    #[test]
    fn channels_strips_and_automation_reach_the_engine() {
        let mut p = Project::default();
        p.strips[1].sends = vec![SendTo { to: 3, level: 0.5, pre: false }];
        p.strips[1].inserts[0] = Insert::new(3);
        p.strips[1].inserts[0].knobs[1] = 1.0;
        let gain = ParamId::new(1, Slot::Strip, STRIP_GAIN);
        let ride = Kind::Automation { param: gain, points: vec![At::new(0.0, 0.1), At::new(1.0, 1.0)] };
        p.clips.push(Clip::new(1, 0, 16, ride));
        let sp = built(&p).project;
        assert_eq!(sp.buses.len(), 3);
        assert_eq!(sp.tracks.len(), 5);
        let drums = &sp.buses[0].strip;
        assert_eq!((drums.sends.len(), drums.inserts.len(), drums.automation[0].points.len()), (1, 1, 2));
        assert_eq!(sp.tracks[0].strip.output, Output::Bus(sp.buses[0].id));
        assert!(!sp.tracks[0].clips.is_empty(), "the kick's pattern is on the playlist");
        let delay = &drums.inserts[0];
        assert_eq!(delay.params.len(), delay.descs().len(), "every knob of the insert is passed");
        assert_eq!(delay.params[1], delay.descs()[1].max);
    }

    #[test]
    fn a_sound_file_becomes_the_deep_synths_own_wave() {
        let path = std::env::temp_dir().join(format!("djsugar-table-{}.wav", std::process::id()));
        let cycle: Vec<f32> =
            (0..RATE).map(|i| (i as f32 * 220.0 * std::f32::consts::TAU / RATE as f32).sin()).collect();
        let stereo: Vec<f32> = cycle.iter().flat_map(|x| [*x, *x]).collect();
        std::fs::write(&path, crate::sounds::wav(2, RATE, &stereo)).unwrap();
        let mut p = Project::default();
        p.channels[4].sound = Sound::Table(path.clone());
        p.patterns[0].notes[4] = vec![Note::new(0, 96, 60, 110)];
        let sp = built(&p).project;
        let studio::TrackSource::Instrument(spec) = &sp.tracks[4].source else { panic!("an instrument") };
        let Inst::Deep { table: Some(id) } = spec.kind else { panic!("the deep synth") };
        assert!(sp.samples.iter().any(|r| r.id == id && r.path.as_ref() == Some(&path)));
        p.channels.iter_mut().take(4).for_each(|c| c.mute = true);
        let out = render(&p, What::Pattern(0), RATE);
        assert!(out[RATE as usize / 5..].iter().any(|x| x.abs() > 0.05), "and is heard");
        // The same file taken apart into its partials, and as grains.
        for sound in [Sound::Partials(path.clone()), Sound::Grains(path.clone())] {
            let mut apart = p.clone();
            apart.channels[4].sound = sound;
            let sp = built(&apart).project;
            let studio::TrackSource::Instrument(spec) = &sp.tracks[4].source else { panic!("an instrument") };
            assert!(matches!(spec.kind, Inst::Partials { image: Some(_) } | Inst::Grains { sample: Some(_) }));
            let out = render(&apart, What::Pattern(0), RATE);
            assert!(out[RATE as usize / 5..].iter().any(|x| x.abs() > 0.05), "and is heard");
        }
        // A slid note slides any synth that has no glide of its own.
        p.patterns[0].notes[4][0].slide = true;
        let studio::TrackSource::Instrument(spec) = &built(&p).project.tracks[4].source else { panic!("still one") };
        assert!(spec.value(djsugar_studio::instrument::deep::at::GLIDE) > 0.0);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_drawn_wavetable_is_heard_and_the_same_one_leaves_the_synth_as_it_is() {
        let mut p = Project::default();
        let sheet = Arc::new(Sheet::default());
        p.channels[4].sound = Sound::Wave(sheet.clone());
        let mut decoded = Decoded::default();
        let mut made = |p: &Project| {
            let b = to_studio(p, &clips(p, What::Pattern(0)), 0, &mut decoded);
            let studio::TrackSource::Instrument(spec) = &b.project.tracks[4].source else { panic!("an instrument") };
            let Inst::Deep { table: Some(id) } = spec.kind else { panic!("the deep synth") };
            b.bank.get(id).unwrap().clone()
        };
        let first = made(&p);
        p.channels[4].sound = Sound::Wave(Arc::new((*sheet).clone()));
        assert!(Arc::ptr_eq(&first, &made(&p)), "alike, it is the same sound");
        let mut drawn = (*sheet).clone();
        drawn.draw(0, (0.0, 1.0), (0.5, 1.0));
        p.channels[4].sound = Sound::Wave(Arc::new(drawn));
        assert!(!Arc::ptr_eq(&first, &made(&p)));
        p.patterns[0].notes[4] = vec![Note::new(0, 96, 60, 110)];
        p.channels.iter_mut().take(4).for_each(|c| c.mute = true);
        let out = render(&p, What::Pattern(0), RATE);
        assert!(out[RATE as usize / 5..].iter().any(|x| x.abs() > 0.05));
    }

    #[test]
    fn the_synth_takes_its_wave_and_glides_only_where_a_note_slides() {
        let mut p = Project::default();
        p.channels[4].sound = Sound::Synth { wave: 2, attack: 9, release: 300, glide: 120 };
        let spec = |p: &Project| match built(p).project.tracks[4].source.clone() {
            studio::TrackSource::Instrument(s) => s.params,
            _ => Vec::new(),
        };
        let params = spec(&p);
        assert_eq!((params[1], params[10], params[SYNTH_GLIDE]), (1.0, 9.0, 0.0));
        p.patterns[0].notes[4] = vec![Note::new(0, 24, 36, 100), Note { slide: true, ..Note::new(24, 24, 43, 100) }];
        assert_eq!(spec(&p)[SYNTH_GLIDE], 120.0);
    }

    #[test]
    fn a_preset_plays_its_own_knobs_and_a_kit_preset_steps_on_its_kick() {
        let mut p = Project::default();
        let pad = PRESETS.iter().position(|x| x.name == "Warm pad").unwrap();
        let kit = PRESETS.iter().position(|x| x.name == "Boom kit").unwrap();
        p.channels[4].sound = Sound::Preset(pad as u16);
        p.channels[3].sound = Sound::Preset(kit as u16);
        p.patterns[0].steps[3][0] = 100;
        let b = built(&p);
        let studio::TrackSource::Instrument(s) = &b.project.tracks[4].source else { panic!("an instrument") };
        assert_eq!(s, &PRESETS[pad].spec());
        let studio::TrackSource::Instrument(k) = &b.project.tracks[3].source else { panic!("an instrument") };
        assert_eq!(k.kind, Inst::Drums);
        let notes = &b.project.patterns.iter().flat_map(|x| &x.notes).map(|n| n.key).collect::<Vec<_>>();
        assert!(notes.contains(&DRUM_KEYS[0]), "{notes:?}");
    }

    #[test]
    fn an_edited_sample_reaches_the_engine_cut_into_slices() {
        let dir = std::env::temp_dir().join(format!("create-slices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hits.wav");
        // Four clicks half a second apart.
        let mut flat = vec![0.0f32; 2 * RATE as usize * 2];
        for k in 0..4 {
            for i in 0..400 {
                let at = 2 * (k * RATE as usize / 2 + i);
                (flat[at], flat[at + 1]) = (0.8, 0.8);
            }
        }
        std::fs::write(&path, crate::sounds::wav(2, RATE, &flat)).unwrap();
        let mut p = Project::default();
        let edit = Edit { slicing: Slicing::Hits, fade_out: 5, gain: -3.0, ..Edit::default() };
        let c = p.add_channel("Hits", Sound::Sample(path, edit));
        let mut decoded = Decoded::default();
        let b = to_studio(&p, &p.clips, 0, &mut decoded);
        let id = b.tracks[c].expect("the sample decodes");
        let track = b.project.tracks.iter().find(|t| t.id == id).unwrap();
        let studio::TrackSource::Instrument(spec) = &track.source else { panic!("an instrument") };
        let Inst::Sampler { slices, .. } = &spec.kind else { panic!("a sampler") };
        assert_eq!(slices.len(), 4, "{slices:?}");
        assert_eq!(decoded.edited.len(), 1, "made once and kept");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pads_reach_the_engine_and_steps_play_the_first() {
        let mut p = Project::default();
        let c = p.add_channel("Pads", Sound::Kit(super::super::pads::Kit::drums()));
        p.channels.iter_mut().take(c).for_each(|ch| ch.mute = true);
        p.patterns[0].steps[c][0] = 127;
        let b = built(&p);
        let track = b.project.track(b.tracks[c].expect("a track")).unwrap();
        let studio::TrackSource::Instrument(spec) = &track.source else { panic!("an instrument") };
        let Inst::Zones { regions } = &spec.kind else { panic!("pads") };
        assert_eq!(regions.len(), 8);
        assert!(regions.iter().all(|r| b.bank.get(r.sample).is_some()));
        let notes: Vec<u8> = b.project.patterns.iter().flat_map(|x| &x.notes).map(|n| n.key).collect();
        assert!(notes.contains(&36));
        let out = render(&p, What::Song, RATE);
        assert!(out.iter().any(|v| v.abs() > 0.2), "the kick is heard");
        p.channels[c].sound = Sound::Multi("/no/such.sf2".into(), 0);
        assert!(built(&p).tracks[c].is_none());
    }

    #[test]
    fn a_pad_goes_to_its_own_strip_and_its_channel_still_turns_it_down() {
        let mut p = Project::default();
        let mut kit = super::super::kits::ready(0).unwrap();
        kit.pads[2].strip = Some(3);
        let c = p.add_channel("Pads", Sound::Kit(kit));
        p.channels.iter_mut().take(c).for_each(|ch| ch.mute = true);
        p.patterns[0].notes[c] = vec![Note::new(0, 24, 38, 127)];
        let bar = (0, 16);
        let peak = |p: &Project, strip: usize| {
            let s = bounce(p, strip, bar, RATE);
            s.left.iter().fold(0.0f32, |m, v| m.max(v.abs()))
        };
        let b = built(&p);
        assert_eq!(b.project.track(b.tracks[c].unwrap()).unwrap().outputs, [b.strips[3]]);
        let loud = peak(&p, 3);
        assert!(loud > 0.05 && peak(&p, 1) == 0.0, "the snare is on its strip alone: {loud}");
        p.channels[c].volume *= 0.5;
        assert!((peak(&p, 3) / loud - 0.5).abs() < 0.02, "{} of {loud}", peak(&p, 3));
        p.channels[c].mute = true;
        assert!(peak(&p, 3) < loud * 0.02);
        // Its channel's strip alone leaves the snare out, its own or the channel alone lets it through.
        p.channels[c].mute = false;
        p.channels[c].volume *= 2.0;
        p.channels[c].strip = 1;
        p.strips[1].solo = true;
        assert!(peak(&p, 0) < loud * 0.02, "{}", peak(&p, 0));
        p.patterns[0].notes[c].push(Note::new(0, 24, 36, 127));
        assert!(peak(&p, 0) > loud * 0.5, "the kick, which goes there, is heard");
        p.patterns[0].notes[c].pop();
        (p.strips[1].solo, p.strips[3].solo) = (false, true);
        assert!(peak(&p, 0) > loud * 0.5);
        (p.strips[3].solo, p.channels[c].solo) = (false, true);
        assert!(peak(&p, 0) > loud * 0.5);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn a_strip_heard_alone_plays_what_comes_into_it_and_only_that() {
        // The hats alone, on a strip of their own into the drums' and sent to the FX.
        let mut p = Project::default();
        let own = p.add_strip("Hat");
        (p.channels[2].strip, p.strips[own].output) = (own, 1);
        p.strips[own].sends = vec![SendTo { to: 3, level: 0.5, pre: false }];
        [0, 1].into_iter().for_each(|c| p.patterns[0].steps[c].fill(0));
        let loud = |p: &Project| render(p, What::Song, RATE).iter().map(|v| v * v).sum::<f32>().sqrt();
        let with = |s: usize| {
            let mut q = p.clone();
            q.strips[s].solo = true;
            loud(&q) / loud(&p)
        };
        // The hats are heard by the drums' strip at 0.8 and the FX' at 0.4 of what they are.
        assert!((with(1) - 0.8 / 1.2).abs() < 0.02, "through another strip: {}", with(1));
        assert!((with(3) - 0.4 / 1.2).abs() < 0.02, "a return without what is dry: {}", with(3));
        assert!(with(2) < 1e-3, "nothing plays into the bass's");
        let mut q = p.clone();
        (q.strips[0].solo, q.strips[2].solo) = (true, true);
        assert!(loud(&q) < 1e-3 * loud(&p), "the master's own takes nothing from the others'");
    }

    #[test]
    fn a_strip_heard_alone_plays_what_comes_through_others_too() {
        let mut p = Project::default();
        let own = p.add_strip("Hat");
        (p.channels[2].strip, p.strips[own].output, p.strips[1].solo) = (own, 1, true);
        for (alone, heard) in [(2, true), (4, false)] {
            p.channels.iter_mut().enumerate().for_each(|(c, ch)| ch.mute = c != alone);
            p.patterns[0].steps[alone][0] = 100;
            let s = bounce(&p, 0, (0, 16), RATE);
            assert_eq!(s.left.iter().any(|v| v.abs() > 0.01), heard, "channel {alone}");
        }
    }

    #[test]
    fn what_ducks_to_a_kit_hears_the_pads_on_other_strips_too() {
        let mut p = Project::default();
        let c = p.add_channel("Pads", Sound::Kit(super::super::kits::ready(0).unwrap()));
        p.patterns[0].notes[c] = vec![Note::new(0, 24, 36, 127)];
        // A kick gates another drum: nothing of it is let through but while the kick is heard.
        p.patterns[0].steps.iter_mut().for_each(|row| row.fill(0));
        p.patterns[0].steps[0][0] = 100;
        p.channels[0].strip = 2;
        let gate = (0..).find(|&n| super::super::effect_kind(n) == Some(&EffectKind::Gate)).unwrap();
        p.strips[2].inserts[0] =
            super::super::Insert { key: Some(super::super::Ear::Channel(c)), ..super::super::Insert::new(gate) };
        let peak = |p: &Project| bounce(p, 2, (0, 16), RATE).left.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let open = peak(&p);
        let Sound::Kit(kit) = &mut p.channels[c].sound else { panic!("pads") };
        kit.pads[0].strip = Some(3);
        assert!(open > 0.05 && (peak(&p) - open).abs() < open * 0.01, "{} of {open}", peak(&p));
        p.channels[c].mute = true;
        assert!((peak(&p) - open).abs() < open * 0.01, "muted it is heard there as well: {}", peak(&p));
        p.patterns[0].notes[c].clear();
        assert!(peak(&p) < open * 0.1, "{} of {open}", peak(&p));
    }

    #[test]
    fn a_cut_clip_plays_on_from_the_cut_and_solo_reaches_the_engine() {
        let mut p = Project::default();
        p.clips[0] = Clip { offset: 8, len: 8, ..p.clips[0].clone() };
        p.channels[1].solo = true;
        let sp = built(&p).project;
        let body = &sp.tracks[0].clips[0].body;
        assert_eq!(*body, studio::ClipBody::Pattern { id: sp.patterns[0].id, offset: ticks(8) });
        assert!(sp.tracks[1].strip.solo && !sp.tracks[0].strip.solo);
    }

    #[test]
    fn the_engine_follows_the_tempo_and_metre_lanes() {
        let mut p = Project { tempo: vec![(16, 140.0)], metre: vec![(16, (3, 4))], ..Project::default() };
        let m = tempo_map(&p, 0);
        assert_eq!((m.bpm_at(0), m.bpm_at(ticks(8)), m.bpm_at(ticks(16))), (124.0, 132.0, 140.0));
        let shifted = tempo_map(&p, 4);
        assert_eq!(shifted.bpm_at(ticks(20)), 140.0, "moved with the song");
        let mut sp = studio::Project::new("c");
        click(&mut sp, &p, 0, 0, 28, &Click::default());
        let accents = sp.patterns[0].notes.iter().filter(|n| n.velocity == 1.0).count();
        assert_eq!((sp.patterns[0].notes.len(), accents), (7, 2), "a bar of four then of three");
        p.tempo.clear();
        assert_eq!(tempo_map(&p, 0).changes().len(), 1);
        let one = render(&p, What::Song, RATE).len();
        p.tempo = vec![(0, 62.0)];
        let slow = render(&p, What::Song, RATE).len();
        assert!(slow > one * 3 / 2, "half the tempo plays longer: {slow} against {one}");
    }

    #[test]
    fn an_audio_clip_reverses_fits_and_fades_on_its_curve() {
        let dir = std::env::temp_dir().join(format!("create-clip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ramp.wav");
        // A second of a tone rising from silence: no beat to hear, so a fit fills the clip.
        let tone = |i: u32| (i as f32 / RATE as f32) * (i as f32 * std::f32::consts::TAU * 441.0 / RATE as f32).sin();
        let flat: Vec<f32> = (0..RATE).flat_map(|i| [tone(i); 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, RATE, &flat)).unwrap();
        let mut p = Project::default();
        let second = f64::from(RATE);
        let mut heard = |c: &Clip| {
            p.clips = vec![c.clone()];
            // Its level around each frame, over a few turns of the tone.
            let out: Vec<f32> = render(&p, What::Song, RATE).chunks(2).map(|f| f[0].abs()).collect();
            move |at: usize| out[at.saturating_sub(150)..at + 150].iter().fold(0.0f32, |m, x| m.max(*x))
        };
        let level = heard(&Clip::new(1, 0, 16, Kind::Audio(path.clone())))(RATE as usize / 2) / 0.5;
        let near = |got: f32, want: f32| assert!((got / level - want).abs() < 0.03, "{got} for {want}");
        let back = heard(&Clip { reverse: true, ..Clip::new(1, 0, 16, Kind::Audio(path.clone())) });
        near(back(4410), 0.9);
        // A bar at 124 BPM is 1.94 seconds: the sound fills it.
        let bar = 16.0 * 60.0 / 124.0 / 4.0;
        let fit = heard(&Clip { fit: true, ..Clip::new(1, 0, 16, Kind::Audio(path.clone())) });
        near(fit((bar * second / 2.0) as usize), 0.5);
        let faded = Clip { fades: (4, 4), curve: 1, ..Clip::new(1, 0, 8, Kind::Audio(path.clone())) };
        let quarter = (bar * second / 4.0) as usize;
        near(heard(&faded)(quarter / 2), quarter as f32 / 2.0 / RATE as f32 * super::super::curve(1, 0.5));
        assert!(heard(&faded)(quarter * 2 + 150) < 0.02, "faded out at its end");
        // Twice as fast at the same pitch, and as a record sped up.
        let fast = Clip { speed: 2.0, ..Clip::new(1, 0, 4, Kind::Audio(path.clone())) };
        near(heard(&fast)(RATE as usize / 4), 0.5);
        near(heard(&Clip { pitch: 12.0, ..fast.clone() })(RATE as usize / 4), 0.5);
        let (_, cut) = fast.halves(2 * STEP).unwrap();
        near(heard(&cut)(RATE as usize / 4), 0.5);
        near(heard(&Clip { gain: 0.5, ..Clip::new(1, 0, 16, Kind::Audio(path.clone())) })(RATE as usize / 2), 0.25);
        // Told its tempo, it follows that and not what is heard: twice the song's plays at half the speed.
        let told = Clip { fit: true, tempo: 248.0, ..Clip::new(1, 0, 16, Kind::Audio(path.clone())) };
        near(heard(&told)(RATE as usize), 0.5);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn one_take_gives_way_to_the_next_without_a_click() {
        let dir = std::env::temp_dir().join(format!("create-seam-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, v: f32| {
            let path = dir.join(name);
            std::fs::write(&path, crate::sounds::wav(2, RATE, &vec![v; RATE as usize * 6])).unwrap();
            path
        };
        let (a, b) = (file("a.wav", 0.5), file("b.wav", -0.5));
        let mut p = Project { bpm: 120.0, clips: Vec::new(), ..Project::default() };
        p.clips.push(Clip { takes: vec![a.clone(), b], ..Clip::new(0, 0, 16, Kind::Audio(a)) });
        p.comp_take(0, 1, (8 * STEP, 16 * STEP));
        let out = render(&p, What::Song, RATE);
        let at = RATE as usize;
        let left = |i: usize| out[i * 2];
        assert!(left(at - 400) > 0.1 && left(at + 800) < -0.1, "{} then {}", left(at - 400), left(at + 800));
        let step = (at - 400..at + 800).map(|i| (left(i + 1) - left(i)).abs()).fold(0.0, f32::max);
        assert!(step < 0.01, "a step of {step} at the join");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_tracks_strip_mute_and_solo_reach_its_audio_and_muted_clips_stay_out() {
        let mut p = Project::default();
        let dir = std::env::temp_dir().join(format!("create-tracks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("one.wav");
        std::fs::write(&path, crate::sounds::wav(2, RATE, &[0.5; 2000])).unwrap();
        p.clips.push(Clip::new(3, 0, 4, Kind::Audio(path)));
        *p.track_mut(3) = Track { strip: 2, ..Track::default() };
        let b = built(&p);
        let audio = b.project.tracks.iter().find(|t| t.name == "Audio").unwrap();
        assert_eq!((audio.strip.output, audio.id), (Output::Bus(b.strips[2]), AUDIO + 3));
        let Kind::Audio(path) = p.clips[1].kind.clone() else { panic!() };
        p.strips[1].inserts[2] = Insert { impulse: Some(p.add_impulse(path)), ..Insert::new(4) };
        let b = built(&p);
        let slots = &b.project.strip(b.strips[1]).unwrap().inserts;
        assert!(slots[0].impulse.is_none() && slots[2].impulse.is_some_and(|id| b.bank.get(id).is_some()));
        p.track_mut(3).solo = true;
        assert!(built(&p).project.tracks[0].clips.is_empty(), "the beat's track is not soloed");
        p.track_mut(3).mute = true;
        assert!(built(&p).project.tracks.iter().all(|t| t.clips.is_empty()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_engine_knows_each_channel_and_strip_by_the_same_id_through_edits() {
        let mut p = Project::default();
        let before = built(&p);
        p.move_channel(4, 0);
        p.clone_channel(1);
        p.move_strip(3, 1);
        p.remove_channel(3);
        let after = built(&p);
        let ids = [before.tracks[4], before.tracks[0], after.tracks[2], before.tracks[2]];
        assert_eq!([after.tracks[0], after.tracks[1], after.tracks[2], after.tracks[3]], ids);
        assert_eq!((after.strips[1], after.strips[2]), (before.strips[3], before.strips[1]));
        let mut all: Vec<u16> = after.tracks.iter().flatten().chain(&after.strips).copied().collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), after.tracks.len() + after.strips.len(), "no two alike");
    }

    #[test]
    fn a_layered_channel_plays_the_others_notes_on_its_own_sound_and_loops_run_on_their_own_count() {
        let mut p = Project::default();
        p.patterns[0].notes[4].push(Note::new(0, 24, 40, 100));
        let l = p.add_channel("Layer", Sound::Preset(3));
        p.channels[4].layers = vec![l];
        p.patterns[0].loops[0] = 12;
        let b = built(&p);
        let of = |c: usize| {
            let t = b.project.track(b.tracks[c].unwrap()).unwrap();
            studio::sequence::events(t, &b.project.patterns, &b.project.tempo)
        };
        assert_eq!(of(l), of(4));
        p.clips[0].len = 48;
        let b = built(&p);
        let t = b.project.track(b.tracks[0].unwrap()).unwrap();
        let ev = studio::sequence::events(t, &b.project.patterns, &b.project.tempo);
        assert_eq!(ev.iter().filter(|e| e.velocity > 0.0).count(), 12, "three kicks to a loop, four loops");
        p.channels[4].mute = true;
        let b = built(&p);
        assert!(b.project.track(b.tracks[l].unwrap()).unwrap().clips.is_empty(), "a muted channel plays nothing on");
    }

    #[test]
    fn every_automated_knob_reaches_the_engines_own() {
        let mut p = Project::default();
        p.strips[1].inserts[4] = Insert::new(2);
        p.strips[1].sends = vec![SendTo { to: 3, level: 0.5, pre: false }];
        let b = built(&p);
        let ids = [
            ParamId::new(0, Slot::Strip, STRIP_GAIN),
            ParamId::new(1, Slot::Strip, studio::param::STRIP_SEND),
            ParamId::new(1, Slot::Strip, studio::param::STRIP_WIDTH),
            ParamId::new(1, Slot::Insert(4), 1),
            ParamId::new(1, Slot::Insert(4), studio::param::INSERT_MIX),
            ParamId::new(4, Slot::Source, CHANNEL_VOLUME),
            ParamId::new(4, Slot::Source, CHANNEL_PAN),
            ParamId::new(4, Slot::Source, CHANNEL_KNOB + 10),
        ];
        for id in ids {
            // The document's knob turned and rebuilt is the engine's knob told.
            p.set_learned(id, 0.3);
            let (to, v) = engine_knob(&p, &b.tracks, &b.strips, id, 0.3).unwrap();
            let got = built(&p).project.value_of(to).unwrap_or_else(|| panic!("{id:?}"));
            assert!((got - v).abs() < 1e-2 * v.abs().max(1.0), "{id:?}: {got} for {v}");
            p.clips.push(Clip::new(1, 0, 16, Kind::Automation { param: id, points: vec![At::new(0.0, 0.3)] }));
            let lanes = built(&p).project;
            let lane = lanes.strip(to.strip).unwrap().automation.last().unwrap().clone();
            assert_eq!(lane.param, to);
        }
        assert!(engine_knob(&p, &b.tracks, &b.strips, TEMPO, 0.3).is_none());
        assert!(engine_knob(&p, &b.tracks, &b.strips, ParamId::new(4, Slot::Source, CHANNEL_PITCH), 0.3).is_none());
    }

    #[test]
    fn a_fitted_sound_cut_where_the_tempo_changes_goes_on_where_it_was() {
        let file = tone("Fitted.wav", 8);
        let whole = Clip { fit: true, tempo: 120.0, ..Clip::new(0, 0, 64, Kind::Audio(file.0.clone())) };
        let (_, half) = whole.halves(32 * STEP).unwrap();
        let p = Project { bpm: 120.0, tempo: vec![(31, 120.0), (32, 160.0)], clips: vec![half], ..Project::default() };
        let (a, _) = audio(&built(&p)).unwrap();
        // Stretched to three quarters of its time, four seconds into it are three.
        let into = a.offset as f64 / f64::from(RATE);
        assert!((into - 3.0).abs() < 0.01, "{into} s in");
    }

    #[test]
    fn a_fitted_loop_stays_on_the_beat_through_every_change_of_tempo() {
        // Sixteen beats at 120, a knock of a tone on each.
        let path = std::env::temp_dir().join(format!("create-crew-{}-Knocks.wav", std::process::id()));
        let beat = RATE as usize / 2;
        let knock = |i: usize| if i % beat < 600 { (i as f32 * 0.25).sin() * 0.8 } else { 0.0 };
        let flat: Vec<f32> = (0..16 * beat).flat_map(|i| [knock(i); 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, RATE, &flat)).unwrap();
        let file = Lent(path);
        let clip = Clip { fit: true, tempo: 120.0, ..Clip::new(0, 0, 64, Kind::Audio(file.0.clone())) };
        for (what, tempo) in [
            ("steady", vec![]),
            ("a jump", vec![(23, 120.0), (24, 160.0)]),
            ("a glide", vec![(8, 120.0), (48, 90.0)]),
            ("a short glide", vec![(24, 120.0), (40, 95.0)]),
        ] {
            let p = Project { bpm: 120.0, tempo, clips: vec![clip.clone()], ..Project::default() };
            let pieces = in_tempo(&clip, &tempo_map(&p, 0)).len();
            let right = match what {
                "steady" => pieces == 1,
                "a jump" => pieces == 3,
                _ => (4..16).contains(&pieces),
            };
            assert!(right, "{what}: {pieces} pieces");
            let out = render(&p, What::Song, RATE);
            let clock = tempo_map(&p, 0);
            for b in 1..16 {
                let want = clock.sample_at(b as f64 * studio::PPQ as f64) / clock.rate() * f64::from(RATE);
                // The first sound after a third of a beat before it.
                let from = want as usize - beat / 3;
                let near = out[from * 2..(from + beat * 2 / 3) * 2].chunks(2);
                let on = near.map(|f| f[0].abs()).position(|v| v > 0.3).expect("a knock");
                let late = ((from + on) as f64 - want) / f64::from(RATE);
                assert!(late.abs() < 0.012, "{what}: beat {b} is {:.0} ms off", late * 1e3);
            }
        }
    }

    #[test]
    fn a_long_fitted_song_follows_a_short_glide_and_a_steady_one_is_stretched_once() {
        let clip = |at| Clip { fit: true, tempo: 125.0, ..Clip::new(0, at, 64, Kind::Audio("/t/a.wav".into())) };
        let long = Clip { len: 2400, ..clip(0) };
        let p = Project { bpm: 120.0, tempo: vec![(800, 120.0), (832, 90.0)], ..Project::default() };
        let pieces = in_tempo(&long, &tempo_map(&p, 0));
        let inside = pieces.iter().filter(|c| (800..832).contains(&c.at)).count();
        assert!(inside >= 8 && pieces.len() < 14, "{inside} of {} pieces under the glide", pieces.len());
        // A fade there is left whole, and only it.
        let ending = Clip { fades: (0, 1584), ..long };
        let pieces = in_tempo(&ending, &tempo_map(&p, 0));
        assert_eq!(pieces.last().map(|c| (c.at, c.fades)), Some((816, (0, 1584))));
        let file = tone("Steady.wav", 8);
        let mut d = Decoded::default();
        for at in (0..50).map(|k| k * 64) {
            let c = Clip { kind: Kind::Audio(file.0.clone()), ..clip(at) };
            let p = Project { bpm: 126.0, clips: vec![c], ..Project::default() };
            to_studio(&p, &p.clips, 0, &mut d);
        }
        assert_eq!(d.clips.len(), 1, "one stretch for them all");
    }

    #[test]
    fn a_line_on_a_pitch_turns_the_wheel_of_each_channel_it_moves() {
        let mut p = Project::default();
        (p.pitch, p.channels[4].pitch) = (2.0, 7.0);
        for param in [ParamId::new(4, Slot::Source, CHANNEL_PITCH), SONG_PITCH] {
            p.clips.push(Clip::new(1, 0, 16, Kind::Automation { param, points: vec![At::new(0.0, 0.5)] }));
        }
        let b = built(&p);
        let lanes = |c: usize| -> Vec<(u8, f32)> {
            let strip = b.project.strip(b.tracks[c].unwrap()).unwrap();
            strip.automation.iter().map(|l| (l.param.index, l.points[0].value)).collect()
        };
        assert_eq!(lanes(4), [(WHEEL, -7.0), (WHEEL_SONG, -2.0)], "from where the notes were laid out");
        let drums: Vec<usize> = (0..p.channels.len()).filter(|&c| !p.channels[c].pitched()).collect();
        assert!(!drums.is_empty() && drums.iter().all(|&c| lanes(c).is_empty()), "drums stay as they are");
    }

    #[test]
    fn a_song_started_late_keeps_its_tempo_glides_and_metres() {
        let p = Project { tempo: vec![(16, 140.0), (32, 100.0)], metre: vec![(16, (3, 4))], ..Project::default() };
        let (whole, late) = (tempo_map(&p, 0), tempo_map(&p, -20));
        for s in [24, 28, 32, 40] {
            assert!((whole.bpm_at(ticks(s)) - late.bpm_at(ticks(s - 20))).abs() < 1e-3, "step {s}");
        }
        assert_eq!((late.bar_at(0).meter.beats, whole.bar_at(ticks(16)).index), (3, 1));
    }

    #[test]
    fn a_whole_sample_step_rings_past_its_step_unless_gated() {
        let dir = std::env::temp_dir().join(format!("create-ring-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("long.wav");
        std::fs::write(&path, crate::sounds::wav(2, RATE, &vec![0.5; RATE as usize * 2])).unwrap();
        let mut p = Project::default();
        let c = p.add_channel("Long", Sound::Sample(path, Edit::default()));
        p.patterns[0].steps[c][0] = 100;
        let len = |p: &Project| {
            let b = built(p);
            let clip = b.project.track(b.tracks[c].unwrap()).unwrap().clips[0].clone();
            let studio::ClipBody::Pattern { id, .. } = clip.body else { panic!() };
            b.project.patterns.iter().find(|x| x.id == id).unwrap().notes[0].len
        };
        assert_eq!(len(&p), (124.0 / 60.0 * studio::PPQ as f64).ceil() as i64, "a second at 124 BPM");
        p.channels[c].play = Play { gate: 50, ..Play::default() };
        assert_eq!(len(&p), ticks(1) / 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn followers_delay_and_outputs_reach_the_engine() {
        let mut p = Project::default();
        // The bass's strip gives way to the kick, and opens its effect with the drums.
        p.strips[2].inserts[0] = Insert::new(3);
        p.strips[2].followers = vec![
            Follow::new(Ear::Channel(0), Slot::Strip, STRIP_GAIN, 1.0, 0.0),
            Follow::new(Ear::Strip(1), Slot::Insert(0), 1, 0.0, 1.0),
            Follow::new(Ear::Strip(1), Slot::Insert(5), 1, 0.0, 1.0),
        ];
        (p.strips[2].delay, p.compensate) = (15.0, false);
        p.channels[4].outputs = vec![3];
        let b = built(&p);
        let bass = b.project.strip(b.strips[2]).unwrap();
        assert_eq!((bass.delay_ms, b.project.compensate, bass.followers.len()), (15.0, false, 2), "slot 6 is empty");
        let (duck, open) = (&bass.followers[0], &bass.followers[1]);
        assert_eq!((duck.from, duck.tap, duck.low, duck.high), (b.tracks[0].unwrap(), KeyTap::PreFx, 0.0, SILENCE));
        let d = &bass.inserts[0].descs()[1];
        assert_eq!((open.from, open.tap, open.low, open.high), (b.strips[1], KeyTap::PostFader, d.min, d.max));
        assert_eq!(b.project.tracks[4].outputs, [b.strips[3]]);
    }
}
