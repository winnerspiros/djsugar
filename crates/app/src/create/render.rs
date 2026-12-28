//! A project handed to the studio engine: each channel a track, each strip a bus, each pattern's notes the
//! engine's patterns, played offline into a WAV for the decks or the library.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use djsugar_studio as studio;
use studio::automation::{Lane, Point};
use studio::fx::{EffectKind, EffectSpec};
use studio::instrument::presets::PRESETS;
use studio::instrument::{DRUM_KEYS, FIRST_SLICE_KEY, InstrumentSpec, Kind as Inst};
use studio::param::{Desc, ParamId, STRIP_GAIN, Slot};
use studio::project::{Output, SampleRef, Send};

use super::sound::{Edit, Heard, Slicing, hear};
use super::{Channel, Clip, Insert, Kind, Project, STEP, Sound};

pub const RATE: u32 = 44_100;
/// What is let ring after the last note, in seconds.
const TAIL: f32 = 1.5;
/// The engine's ticks to one of ours.
pub const TICK: i64 = studio::PPQ / super::PPQ as i64;
/// The synth's knobs we set, and its shape for each of our waves (sine, saw, square, triangle).
const SYNTH_WAVE: usize = 1;
const SYNTH_ATTACK: usize = 10;
const SYNTH_RELEASE: usize = 13;
const SYNTH_GLIDE: usize = 16;
const SHAPES: [f32; 4] = [3.0, 0.0, 1.0, 2.0];
/// The engine's drum part each of ours plays.
const PARTS: [usize; 6] = [0, 2, 3, 4, 5, 6];

/// What to play: the whole playlist, one pattern, or the clips launched, each looped from the bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Song,
    Pattern(usize),
    Launched,
}

/// The steps the launched clips loop over: the longest of them, at least a bar.
pub fn launch_steps(p: &Project) -> u32 {
    p.clips.iter().filter(|c| c.launched).map(|c| c.len).max().unwrap_or(0).max(p.bar_steps())
}

/// The clips played: the song's, the pattern alone, or each launched clip repeated from the start over the
/// longest one.
pub fn clips(p: &Project, what: What) -> Vec<Clip> {
    match what {
        What::Song => p.clips.clone(),
        What::Pattern(i) => vec![Clip::new(0, 0, p.patterns[i].ticks() / STEP, Kind::Pattern(i))],
        What::Launched => {
            let span = launch_steps(p);
            let mut out = Vec::new();
            for c in p.clips.iter().filter(|c| c.launched && c.len > 0) {
                out.extend((0..span.div_ceil(c.len)).map(|k| Clip { at: k * c.len, ..c.clone() }));
            }
            out
        }
    }
}

/// A click on every beat over `steps` from the engine's step `at`, the first of each bar louder, its bars as
/// the metre lane has them with the song's step `shift` before the engine's: the metronome and count-in.
pub fn click(sp: &mut studio::Project, p: &Project, shift: i64, at: u32, steps: u32) {
    let from = i64::from(at) - shift;
    let notes = p
        .beats(from, from + i64::from(steps))
        .into_iter()
        .map(|(b, bar)| {
            let t = (b - from) * i64::from(STEP) * TICK;
            studio::Note::new(t, ticks(1), DRUM_KEYS[1], if bar { 1.0 } else { 0.55 })
        })
        .collect();
    let pat = sp.add_pattern("Click", ticks(steps), notes);
    let id = sp.add_track("Click", studio::TrackSource::Instrument(InstrumentSpec::new(Inst::Drums)));
    if let Some(t) = sp.track_mut(id) {
        let body = studio::ClipBody::Pattern { id: pat, offset: 0 };
        t.clips.push(studio::Clip { start: ticks(at), len: ticks(steps), body });
    }
}

/// The engine's tempo map for the tempo lane, the song's step `shift` before the engine's; a ramp is stepped
/// at each beat.
pub fn tempo_map(p: &Project, shift: i64) -> studio::TempoMap {
    let start = (-shift).max(0) as u32;
    let mut m = studio::TempoMap::new(f64::from(p.bpm_at(start as f32)));
    m.meter = u32::from(p.sig_at(start).0);
    let end = p.tempo.last().map_or(0, |q| q.0);
    let beats = (0..=end).step_by(4).chain(p.tempo.iter().map(|q| q.0));
    let mut at: Vec<u32> = beats.filter(|&s| i64::from(s) + shift > 0).collect();
    at.sort_unstable();
    at.dedup();
    let mut last = m.bpm_at(0);
    for s in at {
        let bpm = f64::from(p.bpm_at(s as f32));
        if (bpm - last).abs() > 1e-3 {
            m.set((i64::from(s) + shift) * i64::from(STEP) * TICK, bpm);
            last = bpm;
        }
    }
    m
}

fn db(level: f32) -> f32 {
    20.0 * level.max(0.001).log10()
}

fn effect_kind(kind: u8) -> Option<EffectKind> {
    Some(match kind {
        1 => EffectKind::Distortion,
        2 => EffectKind::Filter,
        3 => EffectKind::Delay,
        4 => EffectKind::Reverb,
        5 => EffectKind::Chorus,
        6 => EffectKind::Compressor,
        7 => EffectKind::Phaser,
        8 => EffectKind::Flanger,
        9 => EffectKind::Gate,
        10 => EffectKind::Limiter,
        11 => EffectKind::Clipper,
        12 => EffectKind::Width,
        13 => EffectKind::Transient,
        14 => EffectKind::Eq,
        _ => return None,
    })
}

/// The knobs of insert `kind` (of [`super::INSERTS`]); none for Off.
pub fn insert_descs(kind: u8) -> &'static [Desc] {
    effect_kind(kind).map_or(&[], |k| EffectSpec::new(k).descs())
}

fn effect(ins: &Insert) -> Option<EffectSpec> {
    let mut e = EffectSpec::new(effect_kind(ins.kind)?);
    e.params = e.descs().iter().zip(ins.knobs).map(|(d, u)| d.from_unit(u)).collect();
    Some(e)
}

/// The instrument channel `ch` plays, with its knobs; glide only where a note slides, else the synth is polyphonic.
fn instrument(ch: &Channel, slides: bool, sample: Option<(u32, Slices)>) -> Option<InstrumentSpec> {
    let mut spec = InstrumentSpec::new(match &ch.sound {
        Sound::Drum(_) => Inst::Drums,
        Sound::Bass808 => Inst::Bass808,
        Sound::Synth { .. } => Inst::Synth,
        Sound::Sample(..) => {
            let (sample, slices) = sample?;
            Inst::Sampler { sample, slices }
        }
        Sound::Preset(n) => {
            let mut spec = PRESETS[usize::from(*n).min(PRESETS.len() - 1)].spec();
            // A slid note glides; a preset without its own glide takes a short one.
            if slides && spec.kind == Inst::Synth && spec.params[SYNTH_GLIDE] == 0.0 {
                spec.params[SYNTH_GLIDE] = 80.0;
            }
            return Some(spec);
        }
    });
    if let Sound::Synth { wave, attack, release, glide } = ch.sound {
        let mut p: Vec<f32> = spec.descs().iter().map(|d| d.default).collect();
        p[SYNTH_WAVE] = SHAPES[usize::from(wave).min(SHAPES.len() - 1)];
        p[SYNTH_ATTACK] = f32::from(attack);
        p[SYNTH_RELEASE] = f32::from(release).max(1.0);
        p[SYNTH_GLIDE] = if slides { f32::from(glide).max(1.0) } else { 0.0 };
        spec.params = p;
    }
    Some(spec)
}

fn ticks(steps: u32) -> i64 {
    i64::from(steps * STEP) * TICK
}

/// Frame ranges a sample is cut into, and a sample as edited with them.
type Slices = Vec<(usize, usize)>;
type Made = (Arc<studio::Sample>, Slices);

/// Sound files read once and heard once, and their edits made once, kept for the next build.
#[derive(Debug, Default)]
pub struct Decoded {
    /// None for one that would not decode.
    files: HashMap<PathBuf, Option<Arc<studio::Sample>>>,
    heard: HashMap<PathBuf, Heard>,
    edited: HashMap<String, Made>,
    /// Audio clips as they play, by what they are made from.
    clips: HashMap<String, Arc<studio::Sample>>,
}

impl Decoded {
    fn raw(&mut self, path: &Path) -> Option<Arc<studio::Sample>> {
        self.files
            .entry(path.to_owned())
            .or_insert_with(|| {
                let t = sugar_decode::file(path).ok()?;
                let (left, right) = t.frames.iter().map(|f| (f[0], f[1])).unzip();
                Some(Arc::new(studio::Sample::stereo(t.rate as f32, left, right)))
            })
            .clone()
    }

    /// `path` as `edit` makes it for a song at (bpm, root, minor), with its slices; `key` names the result.
    fn get(&mut self, path: &Path, edit: &Edit, key: &str, (bpm, root, minor): (f64, u8, bool)) -> Option<Made> {
        let raw = self.raw(path)?;
        if edit.is_plain() {
            return Some((raw, Vec::new()));
        }
        if let Some(done) = self.edited.get(key) {
            return Some(done.clone());
        }
        let heard = if edit.fit_tempo || edit.fit_key || edit.slicing == Slicing::Beats {
            *self.heard.entry(path.to_owned()).or_insert_with(|| hear(&raw))
        } else {
            Heard::default()
        };
        let (s, slices) = edit.apply(&raw, heard, bpm, root, minor);
        let done = (Arc::new(s), slices);
        self.edited.insert(key.to_owned(), done.clone());
        Some(done)
    }

    /// Audio clip `c` of `path` as it plays from its start: reversed, fitted to the song's tempo (from the
    /// tempo heard, else to fill the clip) and faded on its curve.
    fn clip(&mut self, p: &Project, c: &Clip, path: &Path) -> Option<Arc<studio::Sample>> {
        let bpm = p.bpm_at(c.at as f32);
        let key = format!(
            "{}|{}|{}|{:?}|{}|{}|{}|{bpm}",
            path.display(),
            c.offset,
            c.len,
            c.fades,
            c.curve,
            c.reverse,
            c.fit
        );
        if let Some(done) = self.clips.get(&key) {
            return Some(done.clone());
        }
        let raw = self.raw(path)?;
        let mut s = if c.reverse { raw.reversed() } else { (*raw).clone() };
        let per = 60.0 / f64::from(bpm.max(20.0)) / 4.0 * f64::from(s.rate);
        if c.fit && !s.is_empty() {
            let heard = *self.heard.entry(path.to_owned()).or_insert_with(|| hear(&raw));
            let fill = f64::from(c.offset + c.len) * per / s.len() as f64;
            s = s.stretched(heard.bpm.map_or(fill, |b| b / f64::from(bpm)), 0.0);
        }
        let from = (f64::from(c.offset) * per) as usize;
        let mut s = s.trimmed(from.min(s.len()), (from + (f64::from(c.len) * per) as usize).min(s.len()));
        let n = s.len();
        let (fi, fo) = ((f64::from(c.fades.0) * per) as usize, (f64::from(c.fades.1) * per) as usize);
        for i in 0..n {
            let mut g = 1.0;
            if i < fi {
                g *= super::curve(c.curve, i as f32 / fi as f32);
            }
            if n - i <= fo {
                g *= super::curve(c.curve, (n - i - 1) as f32 / fo as f32);
            }
            s.left[i] *= g;
            s.right[i] *= g;
        }
        let done = Arc::new(s);
        self.clips.insert(key, done.clone());
        Some(done)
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
}

/// The engine's project for `clips`, reading sound files not yet in `decoded`.
pub fn to_studio(p: &Project, clips: &[Clip], decoded: &mut Decoded) -> Built {
    let mut sp = studio::Project::new(&p.name);
    sp.tempo = tempo_map(p, 0);
    let mut bank = studio::Bank::default();
    let (bpm, root) = (f64::from(p.bpm), p.root % 12);
    let minor = super::SCALES[p.scale.min(super::SCALES.len() - 1)].1.contains(&3);
    let mut files: HashMap<String, Option<(u32, Slices)>> = HashMap::new();
    let mut sample = |sp: &mut studio::Project, bank: &mut studio::Bank, path: &Path, edit: &Edit| {
        let key = format!("{}|{}|{bpm}|{root}|{minor}", path.display(), edit.key());
        files
            .entry(key.clone())
            .or_insert_with(|| {
                let (got, slices) = decoded.get(path, edit, &key, (bpm, root, minor))?;
                let id = bank.free_id().max(sp.samples.iter().map(|s| s.id + 1).max().unwrap_or(1));
                bank.put(id, got);
                let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                sp.samples.push(SampleRef { id, name, path: Some(path.to_owned()) });
                Some((id, slices))
            })
            .clone()
    };
    // Strips past the master are buses.
    let buses: Vec<u16> = p.strips.iter().skip(1).map(|s| sp.add_bus(&s.name)).collect();
    let strip_id = |i: usize| if i == 0 { 0 } else { buses[i - 1] };
    let mut tracks = vec![None; p.channels.len()];
    for (i, st) in p.strips.iter().enumerate() {
        let to = st.send.filter(|s| s.0 > i && s.0 < p.strips.len()).map(|(to, l)| (strip_id(to), l));
        let Some(s) = sp.strip_mut(strip_id(i)) else { continue };
        s.gain_db = db(st.volume);
        s.pan = st.pan;
        s.mute = st.mute;
        s.inserts = st.inserts.iter().filter_map(effect).collect();
        if let Some((bus, level)) = to {
            s.sends.push(Send { bus, level_db: db(level), pre_fader: false });
        }
    }
    // Automation clips ride their strip's fader.
    for c in clips {
        let Kind::Automation { strip, points } = &c.kind else { continue };
        let id = strip_id((*strip).min(p.strips.len() - 1));
        let Some(s) = sp.strip_mut(id) else { continue };
        let mut lane = Lane::new(ParamId::new(id, Slot::Strip, STRIP_GAIN));
        let (at, len) = (ticks(c.at), ticks(c.len));
        lane.points = points.iter().map(|q| Point { tick: at + (q.0 * len as f32) as i64, value: db(q.1) }).collect();
        s.automation.push(lane);
    }
    for (ci, ch) in p.channels.iter().enumerate() {
        let file = match &ch.sound {
            Sound::Sample(path, edit) => sample(&mut sp, &mut bank, path, edit),
            _ => None,
        };
        let slides = p.patterns.iter().any(|pat| pat.notes[ci].iter().any(|n| n.slide));
        let Some(spec) = instrument(ch, slides, file) else { continue };
        // Steps play a kit's kick and a sliced sample's first slice.
        let key = match &ch.sound {
            Sound::Drum(d) => DRUM_KEYS[PARTS[usize::from(*d).min(PARTS.len() - 1)]],
            _ if matches!(&spec.kind, Inst::Drums) => DRUM_KEYS[0],
            _ if matches!(&spec.kind, Inst::Sampler { slices, .. } if !slices.is_empty()) => FIRST_SLICE_KEY,
            _ => 60,
        };
        let id = sp.add_track(&ch.name, studio::TrackSource::Instrument(spec));
        tracks[ci] = Some(id);
        let mut ids = HashMap::new();
        for (pi, pat) in p.patterns.iter().enumerate() {
            let mut notes: Vec<studio::Note> = pat.steps[ci]
                .iter()
                .enumerate()
                .filter(|(_, v)| **v > 0)
                .map(|(k, &v)| studio::Note::new(ticks(k as u32), ticks(1), key, f32::from(v) / 127.0))
                .collect();
            let mut sorted = pat.notes[ci].clone();
            sorted.sort_by_key(|n| n.at);
            for (k, n) in sorted.iter().enumerate() {
                // A slide holds the note before into this one, for a legato join.
                if n.slide && k > 0 {
                    let before = sorted[k - 1];
                    let held = i64::from(n.at.saturating_sub(before.at)) * TICK + TICK * 4;
                    if let Some(b) = notes.iter_mut().rev().find(|x| x.key == before.pitch) {
                        b.len = b.len.max(held);
                    }
                }
                notes.push(studio::Note {
                    mute: n.mute,
                    chance: f32::from(n.chance) / 100.0,
                    pan: f32::from(n.pan) / 64.0,
                    bend: f32::from(n.fine) / 100.0,
                    modulation: f32::from(n.modulation) / 127.0,
                    ..studio::Note::new(
                        i64::from(n.at) * TICK,
                        i64::from(n.len) * TICK,
                        n.pitch,
                        f32::from(n.vel) / 127.0,
                    )
                });
            }
            if !notes.is_empty() {
                ids.insert(pi, sp.add_pattern(&pat.name, i64::from(pat.ticks()) * TICK, notes));
            }
        }
        let output =
            if ch.strip == 0 { Output::Master } else { Output::Bus(strip_id(ch.strip.min(p.strips.len() - 1))) };
        let Some(t) = sp.track_mut(id) else { continue };
        t.strip.gain_db = db(ch.volume);
        t.strip.pan = ch.pan;
        t.strip.mute = ch.mute;
        t.strip.solo = ch.solo || p.strips.get(ch.strip).is_some_and(|s| s.solo);
        t.strip.output = output;
        for c in clips {
            let Kind::Pattern(pi) = c.kind else { continue };
            if let Some(&pid) = ids.get(&pi) {
                let body = studio::ClipBody::Pattern { id: pid, offset: ticks(c.offset) };
                t.clips.push(studio::Clip { start: ticks(c.at), len: ticks(c.len), body });
            }
        }
    }
    // Audio clips on one audio track into the master.
    let mut put = Vec::new();
    for c in clips {
        let Kind::Audio(path) = &c.kind else { continue };
        if !c.plain_audio() {
            continue;
        }
        if let Some((sid, _)) = sample(&mut sp, &mut bank, path, &Edit::default()) {
            let rate = bank.get(sid).map_or(RATE as f32, |s| s.rate);
            let offset = (f64::from(c.offset) * p.seconds_per_step() * f64::from(rate)) as u64;
            let body = studio::ClipBody::Audio { sample: sid, offset, gain_db: 0.0 };
            put.push(studio::Clip { start: ticks(c.at), len: ticks(c.len), body });
        }
    }
    // Faded, reversed or fitted clips are made as they play, each a sample of its own.
    for c in clips {
        let Kind::Audio(path) = &c.kind else { continue };
        if c.plain_audio() {
            continue;
        }
        let Some(made) = decoded.clip(p, c, path) else { continue };
        let sid = bank.free_id().max(sp.samples.iter().map(|s| s.id + 1).max().unwrap_or(1));
        bank.put(sid, made);
        sp.samples.push(SampleRef { id: sid, name: format!("Clip {sid}"), path: None });
        let body = studio::ClipBody::Audio { sample: sid, offset: 0, gain_db: 0.0 };
        put.push(studio::Clip { start: ticks(c.at), len: ticks(c.len), body });
    }
    if !put.is_empty() {
        let id = sp.add_track("Audio", studio::TrackSource::Audio);
        if let Some(t) = sp.track_mut(id) {
            t.clips = put;
        }
    }
    let strips = (0..p.strips.len()).map(strip_id).collect();
    Built { project: sp, bank, tracks, strips }
}

/// The project played into interleaved stereo at `rate`.
pub fn render(p: &Project, what: What, rate: u32) -> Vec<f32> {
    let clips = clips(p, what);
    let end = clips.iter().map(|c| c.at + c.len).max().unwrap_or(0);
    let b = to_studio(p, &clips, &mut Decoded::default());
    let setup = studio::Setup::new(rate as f32);
    let out = studio::render(&b.project, &b.bank, &setup, studio::Target::Master, (0, ticks(end)), TAIL);
    out.left.iter().zip(&out.right).flat_map(|(l, r)| [*l, *r]).collect()
}

/// The files a song is exported as: Opus at a bitrate in kbit/s (the default), or lossless FLAC or WAV.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Opus(u32),
    Flac,
    Wav,
}

pub const FORMATS: [Format; 5] = [Format::Opus(256), Format::Opus(192), Format::Opus(128), Format::Flac, Format::Wav];
/// Opus takes only 48 kHz.
pub const OPUS_RATE: u32 = 48_000;

impl Format {
    pub fn label(self) -> &'static str {
        match self {
            // Opus by its bitrate, short to fit the transport.
            Format::Opus(k) if k >= 256 => "256K",
            Format::Opus(k) if k >= 192 => "192K",
            Format::Opus(_) => "128K",
            Format::Flac => "FLAC",
            Format::Wav => "WAV",
        }
    }

    fn ext(self) -> &'static str {
        match self {
            Format::Wav => "wav",
            Format::Flac => "flac",
            Format::Opus(_) => "opus",
        }
    }

    fn rate(self) -> u32 {
        if matches!(self, Format::Opus(_)) { OPUS_RATE } else { RATE }
    }
}

/// Interleaved stereo `frames` at `rate` written to `path` as Opus at `kbits`.
pub fn write_opus(path: &Path, rate: u32, kbits: u32, frames: &[f32]) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let file = std::io::BufWriter::new(std::fs::File::create(path).map_err(err)?);
    let mut w = sugar_opus::OggOpusWriter::new(file, rate, kbits * 1000).map_err(err)?;
    let (left, right): (Vec<f32>, Vec<f32>) = frames.as_chunks::<2>().0.iter().map(|f| (f[0], f[1])).unzip();
    w.push(&left, &right).map_err(err)?;
    std::io::Write::flush(&mut w.finish().map_err(err)?).map_err(err)
}

/// A file name in `dir` from `name` that is not taken yet.
fn free(dir: &Path, name: &str, ext: &str) -> PathBuf {
    let base = crate::sounds::free(dir, name).with_extension("");
    let mut path = base.with_extension(ext);
    let mut n = 2;
    while path.exists() {
        path = PathBuf::from(format!("{}-{n}.{ext}", base.display()));
        n += 1;
    }
    path
}

/// What is played written in `dir` as `format`, named `name`; its file.
pub fn export(p: &Project, what: What, dir: &Path, name: &str, format: Format) -> Result<PathBuf, String> {
    let rate = format.rate();
    let frames = render(p, what, rate);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = free(dir, name, format.ext());
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    match format {
        Format::Wav => std::fs::write(&path, crate::sounds::wav(2, rate, &frames)).map_err(err)?,
        Format::Flac => {
            let mut f = djsugar_engine::FlacFile::create(&path, rate, 24).map_err(err)?;
            f.write(&frames).map_err(err)?;
            f.finish().map_err(err)?;
        }
        Format::Opus(k) => write_opus(&path, rate, k, &frames)?,
    }
    Ok(path)
}

/// Each track's stem of the song (`stems`), or else each pattern alone, written in `dir` as Opus at `kbits`,
/// silent ones left out; the files.
pub fn export_parts(p: &Project, stems: bool, dir: &Path, kbits: u32) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut parts: Vec<(String, Vec<f32>)> = Vec::new();
    if stems {
        let clips = clips(p, What::Song);
        let end = clips.iter().map(|c| c.at + c.len).max().unwrap_or(0);
        let b = to_studio(p, &clips, &mut Decoded::default());
        let setup = studio::Setup::new(OPUS_RATE as f32);
        for t in &b.project.tracks {
            let out = studio::render(&b.project, &b.bank, &setup, studio::Target::Stem(t.id), (0, ticks(end)), TAIL);
            parts.push((t.name.clone(), out.left.iter().zip(&out.right).flat_map(|(l, r)| [*l, *r]).collect()));
        }
    } else {
        for (i, pat) in p.patterns.iter().enumerate() {
            parts.push((pat.name.clone(), render(p, What::Pattern(i), OPUS_RATE)));
        }
    }
    let mut files = Vec::new();
    for (name, frames) in parts.into_iter().filter(|(_, f)| f.iter().any(|x| x.abs() > 1e-4)) {
        let path = free(dir, &format!("{} - {name}", p.name), "opus");
        write_opus(&path, OPUS_RATE, kbits, &frames)?;
        files.push(path);
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        p.strips[1].send = Some((3, 0.5));
        p.strips[1].inserts[0] = Insert::new(3);
        p.strips[1].inserts[0].knobs[1] = 1.0;
        let ride = Kind::Automation { strip: 1, points: vec![(0.0, 0.1), (1.0, 1.0)] };
        p.clips.push(Clip::new(1, 0, 16, ride));
        let sp = to_studio(&p, &p.clips, &mut Decoded::default()).project;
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
    fn the_synth_takes_its_wave_and_glides_only_where_a_note_slides() {
        let mut p = Project::default();
        p.channels[4].sound = Sound::Synth { wave: 2, attack: 9, release: 300, glide: 120 };
        let spec = |p: &Project| match &to_studio(p, &p.clips, &mut Decoded::default()).project.tracks[4].source {
            studio::TrackSource::Instrument(s) => s.params.clone(),
            _ => Vec::new(),
        };
        let params = spec(&p);
        assert_eq!((params[SYNTH_WAVE], params[SYNTH_ATTACK], params[SYNTH_GLIDE]), (1.0, 9.0, 0.0));
        p.patterns[0].notes[4] = vec![
            super::super::Note::new(0, 24, 36, 100),
            super::super::Note { slide: true, ..super::super::Note::new(24, 24, 43, 100) },
        ];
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
        let b = to_studio(&p, &p.clips, &mut Decoded::default());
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
        let b = to_studio(&p, &p.clips, &mut decoded);
        let id = b.tracks[c].expect("the sample decodes");
        let track = b.project.tracks.iter().find(|t| t.id == id).unwrap();
        let studio::TrackSource::Instrument(spec) = &track.source else { panic!("an instrument") };
        let Inst::Sampler { slices, .. } = &spec.kind else { panic!("a sampler") };
        assert_eq!(slices.len(), 4, "{slices:?}");
        assert_eq!(decoded.edited.len(), 1, "made once and kept");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_cut_clip_plays_on_from_the_cut_and_solo_reaches_the_engine() {
        let mut p = Project::default();
        p.clips[0] = Clip { offset: 8, len: 8, ..p.clips[0].clone() };
        p.channels[1].solo = true;
        let sp = to_studio(&p, &p.clips, &mut Decoded::default()).project;
        let body = &sp.tracks[0].clips[0].body;
        assert_eq!(*body, studio::ClipBody::Pattern { id: sp.patterns[0].id, offset: ticks(8) });
        assert!(sp.tracks[1].strip.solo && !sp.tracks[0].strip.solo);
    }

    #[test]
    fn launched_clips_loop_over_the_longest() {
        let mut p = Project::default();
        p.clips[0].launched = true;
        p.clips.push(Clip { launched: true, ..Clip::new(1, 40, 64, Kind::Pattern(0)) });
        let c = clips(&p, What::Launched);
        assert_eq!(launch_steps(&p), 64);
        assert_eq!(c.iter().map(|c| (c.track, c.at)).collect::<Vec<_>>(), [(0, 0), (0, 16), (0, 32), (0, 48), (1, 0)]);
    }

    #[test]
    fn stems_and_patterns_export_as_opus_each() {
        let dir = std::env::temp_dir().join(format!("create-parts-{}", std::process::id()));
        let mut p = Project::default();
        p.add_pattern();
        p.patterns[1].steps[1][0] = 100;
        let stems = export_parts(&p, true, &dir, 128).unwrap();
        let pats = export_parts(&p, false, &dir, 128).unwrap();
        assert_eq!((stems.len(), pats.len()), (3, 2), "the kick, snare and hat sound; the bass is silent");
        for f in stems.iter().chain(&pats) {
            assert_eq!(f.extension().unwrap(), "opus");
            assert_eq!(&std::fs::read(f).unwrap()[..4], b"OggS");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_engine_follows_the_tempo_and_metre_lanes() {
        let mut p = Project { tempo: vec![(16, 140.0)], metre: vec![(16, (3, 4))], ..Project::default() };
        let m = tempo_map(&p, 0);
        assert_eq!((m.bpm_at(0), m.bpm_at(ticks(8)), m.bpm_at(ticks(16))), (124.0, 132.0, 140.0));
        let shifted = tempo_map(&p, 4);
        assert_eq!(shifted.bpm_at(ticks(20)), 140.0, "moved with the song");
        let mut sp = studio::Project::new("c");
        click(&mut sp, &p, 0, 0, 28);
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
        // A second rising from silence: no beat to hear, so a fit fills the clip.
        let flat: Vec<f32> = (0..RATE).flat_map(|i| [i as f32 / RATE as f32; 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, RATE, &flat)).unwrap();
        let mut p = Project::default();
        let mut c = Clip::new(1, 0, 16, Kind::Audio(path.clone()));
        c.reverse = true;
        let mut d = Decoded::default();
        let back = d.clip(&p, &c, &path).unwrap();
        assert!(back.left[10] > 0.9 && back.left[back.len() - 10] < 0.1, "played backwards");
        c.fit = true;
        let fit = d.clip(&p, &c, &path).unwrap();
        let want = 16.0 * p.seconds_per_step() * f64::from(RATE);
        assert!((fit.len() as f64 / want - 1.0).abs() < 0.02, "{} frames against {want}", fit.len());
        (c.reverse, c.fit, c.fades, c.curve) = (false, false, (4, 4), 1);
        let faded = d.clip(&p, &c, &path).unwrap();
        let q = faded.len() / 4;
        assert!(faded.left[0] == 0.0 && faded.left[q / 2] < 0.25 * flat[q] && faded.left[faded.len() - 1] == 0.0);
        p.clips = vec![c];
        let sp = to_studio(&p, &p.clips, &mut d).project;
        let audio = sp.tracks.iter().find(|t| t.name == "Audio").unwrap();
        assert!(matches!(audio.clips[0].body, studio::ClipBody::Audio { offset: 0, .. }), "made as it plays");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn export_writes_wav_flac_and_opus() {
        let dir = std::env::temp_dir().join(format!("create-export-{}", std::process::id()));
        let all = [
            (Format::Wav, &b"RIFF"[..]),
            (Format::Flac, b"fLaC"),
            (Format::Opus(256), b"OggS"),
            (Format::Opus(128), b"OggS"),
        ];
        for (format, magic) in all {
            let path = export(&Project::default(), What::Song, &dir, "beat", format).unwrap();
            assert_eq!(path.extension().unwrap(), format.ext());
            let got = std::fs::read(&path).unwrap();
            assert_eq!(&got[..4], magic, "{format:?}");
            let back = sugar_decode::file(&path).unwrap();
            assert!(back.frames.iter().any(|f| f[0].abs() > 0.01), "{format:?} reads back with the beat in it");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
