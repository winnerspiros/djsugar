//! A song's map: its bars, sections, singing, places to mix in and out, loops and a few measured traits, found
//! from one decode at a low rate with no neural model. The sections come from bar-level repetition of tone and
//! timbre, so a chorus is found by coming back, not by being loud.

use std::path::{Path, PathBuf};

use realfft::RealFftPlanner;

use crate::key::Key;
use crate::phrases::PhraseKind;

/// Bumped whenever the finder changes, so older maps are made again.
pub const VERSION: u32 = 2;
/// The rate the cheap pass reads a song at: everything it measures lies below 5.5 kHz.
pub const RATE: u32 = 11_025;
const WIN: usize = 1024;
const HOP: usize = 512;
const BINS: usize = WIN / 2 + 1;
/// A bar counts as sung from this share of its frames carrying a voiced, moving pitch.
const SUNG: f32 = 0.30;
/// Below this forwardness (0-100) a voice is soft enough to blend another song over.
pub const SOFT_VOICE: u8 = 35;

/// Where the singing figures came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceFrom {
    /// The mid band's moving pitch: also takes a synth lead for a voice.
    Guess,
    /// The vocal network's kept levels.
    Network,
}

/// How the voice is delivered, from how steady its pitch is and how fast its syllables come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    None,
    Sung,
    Rapped,
    Spoken,
}

impl Delivery {
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Sung => "sung",
            Self::Rapped => "rapped",
            Self::Spoken => "spoken",
        }
    }

    fn from_name(s: &str) -> Self {
        [Self::Sung, Self::Rapped, Self::Spoken].into_iter().find(|d| d.name() == s).unwrap_or(Self::None)
    }
}

/// One bar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bar {
    pub start: f64,
    /// Its level, 0 (-60 dB) to 100 (0 dB): comparable between songs.
    pub level: u8,
    /// 1 (the song's quietest bar) to 10 (its loudest).
    pub energy: u8,
    /// How much of it is sung, 0 to 100.
    pub vocal: u8,
    /// How forward the voice is against the music, 0 (a whisper under the beat) to 100 (shouted, or a doubled lead).
    pub forward: u8,
    /// The voice's middle note (MIDI number), 0 when none was sure.
    pub pitch: u8,
    /// Bass, mid and high levels, 0 to 100 like `level`.
    pub bands: [u8; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    pub bar: u32,
    pub bars: u32,
    pub start: f64,
    pub end: f64,
    pub kind: PhraseKind,
    /// How sure the finder is of its kind, 0 to 100.
    pub sure: u8,
    /// Sections with the same number repeat each other.
    pub group: u8,
    pub energy: u8,
    pub vocal: u8,
}

/// A place to mix in (at the start) or out (toward the end) with a beat and no forward voice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Door {
    pub bar: u32,
    pub bars: u32,
    pub out: bool,
    /// The loudest voice in it, as [`Bar::forward`]; 0 when nobody sings.
    pub voice: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loop {
    pub bar: u32,
    pub bars: u32,
    /// How cleanly its end meets its start, 0 to 100.
    pub seam: u8,
    pub sung: bool,
}

/// The singing over the whole song.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Voice {
    pub from: VoiceFrom,
    /// Share of bars sung, 0 to 100.
    pub share: u8,
    /// Lowest, middle and highest note sung (MIDI), 0 when none.
    pub low: u8,
    pub centre: u8,
    pub high: u8,
    /// How much each pitch class is sung, counted from C, 0 to 255.
    pub notes: [u8; 12],
    /// Spectral centre of the voice, in tens of Hz.
    pub bright: u8,
    pub forward: u8,
    pub delivery: Delivery,
}

impl Voice {
    pub fn register(&self) -> &'static str {
        match self.centre {
            0 => "none",
            1..57 => "low",
            57..=69 => "middle",
            _ => "high",
        }
    }

    pub fn tone(&self) -> &'static str {
        if self.share == 0 {
            return "none";
        }
        match u32::from(self.bright) * 10 {
            0 => "none",
            1..1000 => "dark",
            1000..1600 => "warm",
            1600..2400 => "bright",
            _ => "airy",
        }
    }

    /// The share of the sung notes that lie in `key`'s scale, 0 to 1; 1 when nothing is sung.
    pub fn fits(&self, key: Key) -> f32 {
        let scale: [u8; 7] = if key.minor { [0, 2, 3, 5, 7, 8, 10] } else { [0, 2, 4, 5, 7, 9, 11] };
        let all: u32 = self.notes.iter().map(|&n| u32::from(n)).sum();
        if all == 0 {
            return 1.0;
        }
        let inside: u32 = scale.iter().map(|s| u32::from(self.notes[usize::from((key.tonic + s) % 12)])).sum();
        inside as f32 / all as f32
    }
}

/// Measured traits behind a song's mood; no invented labels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mood {
    /// Spectral centre of the whole song, 0 (dull) to 100 (bright).
    pub bright: u8,
    /// How much the level moves between parts, 0 to 100.
    pub dynamic: u8,
    /// Onsets a second, in tenths.
    pub dense: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SongMap {
    pub version: u32,
    /// Made from tags and a guess, the song not yet heard.
    pub guessed: bool,
    pub bpm: f32,
    /// Where the first whole bar starts, in seconds.
    pub downbeat: f64,
    pub duration: f64,
    pub key: Option<Key>,
    /// Integrated loudness in LUFS, when known.
    pub loudness: Option<f32>,
    /// One figure to compare songs by, 0 to 100.
    pub energy: u8,
    pub bars: Vec<Bar>,
    pub sections: Vec<Section>,
    pub doors: Vec<Door>,
    pub loops: Vec<Loop>,
    pub voice: Voice,
    pub mood: Mood,
}

impl SongMap {
    /// A map from what is known without hearing the song: its tempo and key, marked as guessed.
    pub fn guess(bpm: f32, key: Option<Key>, duration: f64) -> Self {
        SongMap {
            version: VERSION,
            guessed: true,
            bpm,
            downbeat: 0.0,
            duration,
            key,
            loudness: None,
            energy: (((bpm - 80.0) / 60.0).clamp(0.0, 1.0) * 60.0 + 20.0) as u8,
            bars: Vec::new(),
            sections: Vec::new(),
            doors: Vec::new(),
            loops: Vec::new(),
            voice: Voice {
                from: VoiceFrom::Guess,
                share: 0,
                low: 0,
                centre: 0,
                high: 0,
                notes: [0; 12],
                bright: 0,
                forward: 0,
                delivery: Delivery::None,
            },
            mood: Mood::default(),
        }
    }

    /// Seconds a bar lasts.
    pub fn bar_seconds(&self) -> f64 {
        if self.bpm > 0.0 { 240.0 / f64::from(self.bpm) } else { 0.0 }
    }

    /// The bar playing at `seconds`.
    pub fn bar_at(&self, seconds: f64) -> u32 {
        let b = self.bar_seconds();
        if b <= 0.0 { 0 } else { ((seconds - self.downbeat) / b).floor().max(0.0) as u32 }
    }
}

/// Where a song's map is kept: beside its kept analysis, under the same key (the file's path, size and time).
pub fn kept_at(path: &Path) -> Option<PathBuf> {
    crate::cache::entry(path).map(|e| e.with_extension("map"))
}

/// The kept map of `path`, if it is a heard map of this finder's version.
pub fn kept(path: &Path) -> Option<SongMap> {
    let m = read(&std::fs::read_to_string(kept_at(path)?).ok()?)?;
    let why = stale(&m);
    if let Some(why) = why {
        crate::note(&format!("song map of {} made again: the kept one {why}", path.display()));
    }
    why.is_none().then_some(m)
}

/// Why a kept map must be made again, if it must: a guessed map always gives way to the heard one.
fn stale(m: &SongMap) -> Option<&'static str> {
    if m.guessed {
        Some("was only guessed from the title")
    } else if m.version != VERSION {
        Some("is of an older finder")
    } else {
        None
    }
}

pub fn keep(path: &Path, map: &SongMap) {
    let Some(file) = kept_at(path) else { return };
    let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")));
    let tmp = file.with_extension("map-tmp");
    if std::fs::write(&tmp, write(map)).is_ok() {
        let _ = std::fs::rename(tmp, file);
    }
}

/// Why a file gives no map: kept beside where its map would be, so the file is not tried again at every launch.
pub const REFUSED: &str = "too short or no tempo";

/// Keeps that `path` gave [`REFUSED`] to this finder; its key holds the file's size and time of change.
pub fn refuse(path: &Path) {
    let Some(file) = kept_at(path) else { return };
    let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")));
    let _ = std::fs::write(file.with_extension("refused"), VERSION.to_string());
}

/// Whether `path`, as it is now, was refused by this finder: a changed file or finder tries again.
pub fn refused(path: &Path) -> bool {
    kept_at(path)
        .and_then(|f| std::fs::read_to_string(f.with_extension("refused")).ok())
        .is_some_and(|text| refusal_holds(&text))
}

fn refusal_holds(text: &str) -> bool {
    text.trim().parse() == Ok(VERSION)
}

/// What the cheap pass can reuse from earlier work on the song.
#[derive(Clone, Debug, Default)]
pub struct Known {
    /// Tempo and the first beat in seconds.
    pub grid: Option<(f64, f64)>,
    /// The first beat is a bar's start.
    pub downbeat_sure: bool,
    pub key: Option<Key>,
    pub loudness: Option<f32>,
    /// The vocal network's levels, [`crate::vocals::RATE`] a second.
    pub vocals: Option<Vec<u8>>,
}

/// What each analysis frame holds.
struct Frame {
    bands: [f32; 3],
    chroma: [f32; 12],
    /// Low-band rise: a kick.
    kick: f32,
    /// Rise over all bands: any onset.
    onset: f32,
    centroid: f32,
}

/// Maps a song from its mono samples at [`RATE`]. None when it is too short or has no tempo.
pub fn map(mono: &[f32], known: &Known) -> Option<SongMap> {
    if mono.len() < WIN * 8 {
        return None;
    }
    let rate = f64::from(RATE);
    let fs = rate / HOP as f64;
    let (mags, frames) = spectra(mono)?;
    let count = frames.len();
    let (bpm, first) = match known.grid {
        Some(g) if g.0 > 0.0 => g,
        _ => tempo(&frames.iter().map(|f| f.onset).collect::<Vec<_>>(), fs)?,
    };
    let beat = 60.0 / bpm;
    let bar_len = beat * 4.0;
    let mut first = first.rem_euclid(bar_len);
    if !known.downbeat_sure {
        first = downbeat(&frames, fs, first, beat);
    }
    let bar_count = ((count as f64 / fs - first) / bar_len).floor() as usize;
    if bar_count < 8 {
        return None;
    }
    let span = |b: usize| {
        let s = ((first + b as f64 * bar_len) * fs) as usize;
        (s, (((first + (b + 1) as f64 * bar_len) * fs) as usize).min(count))
    };
    let db = |p: f32| (10.0 * (p.max(1e-12)).log10()).clamp(-60.0, 0.0);
    let to100 = |d: f32| ((d + 60.0) / 60.0 * 100.0).round().clamp(0.0, 100.0) as u8;
    // Per bar: levels, chroma, and the voice found in what moves against the bar's steady spectrum.
    let norm = (WIN as f32 / 4.0).powi(2);
    let mut feats: Vec<Vec<f32>> = Vec::with_capacity(bar_count);
    let mut bars = Vec::with_capacity(bar_count);
    let mut voiced_pitches: Vec<(f32, f32)> = Vec::new();
    let mut vstats = VoiceStats::default();
    for b in 0..bar_count {
        let (s, e) = span(b);
        let n = (e - s).max(1) as f32;
        let mut bands = [0f32; 3];
        let mut chroma = [0f32; 12];
        let mut cent = 0.0;
        for f in &frames[s..e] {
            for k in 0..3 {
                bands[k] += f.bands[k] / n / norm;
            }
            for k in 0..12 {
                chroma[k] += f.chroma[k];
            }
            cent += f.centroid / n;
        }
        let total: f32 = chroma.iter().sum::<f32>().max(1e-9);
        let level = db(bands.iter().sum());
        let v = voice_in(&mags[s..e], &frames[s..e], &mut vstats);
        let mut feat: Vec<f32> = chroma.iter().map(|c| c / total * 4.0).collect();
        // Levels count twice: a part coming in or dropping out is the strongest sign of a new section.
        feat.extend(bands.iter().flat_map(|&p| [db(p) / 10.0; 2]));
        feat.push(cent / 1000.0);
        feats.push(feat);
        if v.share >= SUNG {
            voiced_pitches.extend(v.pitches.iter().copied());
        }
        bars.push(Bar {
            start: first + b as f64 * bar_len,
            level: to100(level),
            energy: 0,
            vocal: (v.share * 100.0).round().min(100.0) as u8,
            forward: v.forward,
            pitch: v.pitch,
            bands: bands.map(|p| to100(db(p))),
        });
    }
    let from = match &known.vocals {
        Some(levels) if !levels.is_empty() => {
            let per = crate::vocals::RATE;
            for bar in &mut bars {
                let (a, z) = ((bar.start * per) as usize, ((bar.start + bar_len) * per) as usize);
                let part = &levels[a.min(levels.len())..z.min(levels.len())];
                let mean = part.iter().map(|&l| f32::from(l)).sum::<f32>() / part.len().max(1) as f32;
                bar.vocal = (mean / 255.0 * 100.0 * 1.6).min(100.0) as u8;
                if bar.vocal < (SUNG * 100.0) as u8 {
                    bar.forward = 0;
                }
            }
            VoiceFrom::Network
        }
        _ => VoiceFrom::Guess,
    };
    let (lo, hi) = bars.iter().fold((100u8, 0u8), |(l, h), b| (l.min(b.level), h.max(b.level)));
    for bar in &mut bars {
        bar.energy = 1 + ((f32::from(bar.level - lo) / f32::from((hi - lo).max(1))) * 9.0).round() as u8;
    }
    let sections = sections(&feats, &bars, first, bar_len);
    let doors = doors(&bars, &sections);
    let loops = loops(&feats, &bars, &sections);
    let sung_bars = bars.iter().filter(|b| b.vocal >= (SUNG * 100.0) as u8).count();
    let voice = summarise_voice(&voiced_pitches, &bars, sung_bars, &vstats, from);
    let seconds = count as f64 / fs;
    let onsets = frames.iter().map(|f| f.onset).collect::<Vec<_>>();
    let dense = peaks(&onsets) as f64 / seconds;
    let mut levels: Vec<u8> = bars.iter().map(|b| b.level).collect();
    levels.sort_unstable();
    let top = f32::from(levels[levels.len() * 3 / 4]);
    let spread = f32::from(levels[levels.len() * 9 / 10] - levels[levels.len() / 10]);
    let cent = frames.iter().map(|f| f.centroid).sum::<f32>() / count as f32;
    let bass = bars.iter().map(|b| f32::from(b.bands[0])).sum::<f32>() / bars.len() as f32;
    let energy = 0.4 * ((top - 50.0) / 40.0).clamp(0.0, 1.0)
        + 0.25 * (dense as f32 / 4.0).clamp(0.0, 1.0)
        + 0.15 * ((bpm as f32 - 85.0) / 55.0).clamp(0.0, 1.0)
        + 0.2 * ((bass - 45.0) / 40.0).clamp(0.0, 1.0);
    Some(SongMap {
        version: VERSION,
        guessed: false,
        bpm: bpm as f32,
        downbeat: first,
        duration: seconds,
        key: known.key,
        loudness: known.loudness,
        energy: (energy * 100.0).round() as u8,
        bars,
        sections,
        doors,
        loops,
        voice,
        mood: Mood {
            bright: ((cent - 200.0) / 20.0).clamp(0.0, 100.0) as u8,
            dynamic: (spread * 3.0).min(100.0) as u8,
            dense: (dense * 10.0).min(255.0) as u8,
        },
    })
}

/// Each window's magnitudes and the cues taken from them, a window every [`HOP`] samples.
fn spectra(mono: &[f32]) -> Option<(Vec<Vec<f32>>, Vec<Frame>)> {
    let mut planner = RealFftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(WIN);
    let window: Vec<f32> =
        (0..WIN).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WIN as f32).cos()).collect();
    let (mut input, mut out) = (fft.make_input_vec(), fft.make_output_vec());
    // Each bin's frequency, band and pitch class, worked out once instead of in every window.
    let hz: Vec<f32> = (0..BINS).map(|b| b as f32 * RATE as f32 / WIN as f32).collect();
    let band: Vec<usize> = hz.iter().map(|&f| usize::from(f >= 150.0) + usize::from(f >= 2000.0)).collect();
    let class: Vec<Option<usize>> = hz
        .iter()
        .map(|&f| {
            (80.0..2000.0)
                .contains(&f)
                .then(|| ((12.0 * (f / 440.0).log2() + 69.0).round() as i32).rem_euclid(12) as usize)
        })
        .collect();
    let count = (mono.len() - WIN) / HOP;
    let mut mags: Vec<Vec<f32>> = Vec::with_capacity(count);
    let mut frames = Vec::with_capacity(count);
    let mut prev = vec![0f32; BINS];
    for n in 0..count {
        for ((x, &s), &w) in input.iter_mut().zip(&mono[n * HOP..n * HOP + WIN]).zip(&window) {
            *x = s * w;
        }
        fft.process(&mut input, &mut out).ok()?;
        let mag: Vec<f32> = out.iter().map(|c| c.norm()).collect();
        let mut f = Frame { bands: [0.0; 3], chroma: [0.0; 12], kick: 0.0, onset: 0.0, centroid: 0.0 };
        let (mut num, mut den) = (0.0, 1e-9);
        for b in 1..BINS {
            let (m, h) = (mag[b], hz[b]);
            let p = m * m;
            f.bands[band[b]] += p;
            if let Some(c) = class[b] {
                f.chroma[c] += m;
            }
            let rise = (m - prev[b]).max(0.0);
            f.onset += rise;
            if h < 150.0 {
                f.kick += rise;
            }
            num += h * p;
            den += p;
        }
        f.centroid = num / den;
        prev.clone_from(&mag);
        mags.push(mag);
        frames.push(f);
    }
    Some((mags, frames))
}

/// Tempo and first beat from the onsets alone, for a song with no kept grid: the lag that repeats best, folded
/// into 85-175 bpm, and the beat phase where the onsets fall.
fn tempo(onset: &[f32], fs: f64) -> Option<(f64, f64)> {
    let mean = onset.iter().sum::<f32>() / onset.len().max(1) as f32;
    let x: Vec<f32> = onset.iter().map(|o| o - mean).collect();
    let lag = |bpm: f64| 60.0 * fs / bpm;
    let (lo, hi) = (lag(180.0).floor() as usize, lag(70.0).ceil() as usize);
    if x.len() < hi * 8 {
        return None;
    }
    let ac = |l: usize| x.iter().zip(&x[l..]).map(|(a, b)| a * b).sum::<f32>();
    let best = (lo..=hi).max_by(|&a, &b| ac(a).total_cmp(&ac(b)))?;
    // Refine between frames: the peak's neighbours give its fraction.
    let (a, b, c) = (ac(best - 1), ac(best), ac(best + 1));
    // Only a peak that bends down has a fraction; a flat or upturned one divided by almost nothing sent the
    // tempo negative or infinite, and the folding below then never ended (the map's thread spun for good).
    let bend = f64::from(a - 2.0 * b + c);
    let frac = if bend < 0.0 { (0.5 * f64::from(a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
    let mut bpm = 60.0 * fs / (best as f64 + frac);
    if !bpm.is_finite() || bpm <= 0.0 {
        return None;
    }
    while bpm < 85.0 {
        bpm *= 2.0;
    }
    while bpm > 175.0 {
        bpm /= 2.0;
    }
    // The lag is a whole number of frames: the tempo and phase are refined together on a comb over the song.
    let comb = |bpm: f64, p: f64| {
        let period = 60.0 * fs / bpm;
        let (mut sum, mut t) = (0.0, p);
        while (t as usize) < onset.len() {
            sum += onset[t as usize];
            t += period;
        }
        sum
    };
    let best_at = |bpm: f64| {
        let period = 60.0 * fs / bpm;
        (0..32)
            .map(|k| k as f64 * period / 32.0)
            .map(|p| (comb(bpm, p), p))
            .fold((0.0, 0.0), |a, b| if b.0 > a.0 { b } else { a })
    };
    let (mut top, mut phase) = (0.0, 0.0);
    let rough = bpm;
    for k in -60..=60 {
        let b = rough + f64::from(k) * 0.05;
        let (sc, p) = best_at(b);
        if sc > top {
            (top, phase, bpm) = (sc, p, b);
        }
    }
    Some((bpm, phase / fs))
}

/// Maps a file: one decode to [`RATE`], reusing its kept grid, key, loudness and vocal levels. Never runs a model.
pub fn map_file(path: &Path, keep_going: impl Fn() -> bool) -> Result<SongMap, String> {
    let mono = mono_of(path, keep_going)?;
    map_mono(path, &mono)
}

/// [`map_file`] for a song decoded elsewhere (by the phone's own decoders, where these know not its codec).
pub fn map_frames(path: &Path, rate: u32, frames: &[[f32; 2]]) -> Result<SongMap, String> {
    let step = f64::from(rate) / f64::from(RATE);
    let mono: Vec<f32> = (0..(frames.len() as f64 / step) as usize)
        .map(|i| {
            let span = &frames[(i as f64 * step) as usize..(((i + 1) as f64 * step) as usize).min(frames.len())];
            span.iter().map(|p| (p[0] + p[1]) * 0.5).sum::<f32>() / span.len().max(1) as f32
        })
        .collect();
    map_mono(path, &mono)
}

/// The map of a song's mono samples at [`RATE`], with what its analysis already knows of it.
fn map_mono(path: &Path, mono: &[f32]) -> Result<SongMap, String> {
    let mut known = Known::default();
    if let Some(a) = crate::cache::load(path) {
        if a.bpm > 0.0 {
            known.grid = Some((a.bpm, a.first_beat));
        }
        known.key = a.key;
        known.loudness = a.loudness.map(|l| l.lufs);
    }
    known.vocals = crate::vocals::cached(path);
    if known.key.is_none() {
        let mut k = crate::key::KeyDetector::new(f64::from(RATE));
        for &x in mono {
            k.push(x);
        }
        known.key = k.key();
    }
    map(mono, &known).ok_or_else(|| REFUSED.into())
}

/// The song as mono samples at [`RATE`], from one decode; Err "stopped" once `keep_going` turns false.
pub(crate) fn mono_of(path: &Path, keep_going: impl Fn() -> bool) -> Result<Vec<f32>, String> {
    let mut mono = Vec::new();
    let (mut acc, mut pos, mut step) = (0f32, 0f64, 0f64);
    let mut stopped = false;
    crate::decode::Decoder::open(path)?.stream(|rate, pcm| {
        step = f64::from(rate) / f64::from(RATE);
        // A box filter over each output sample's span is enough below 5 kHz for what is measured here.
        for p in pcm.as_chunks::<2>().0 {
            acc += (p[0] + p[1]) * 0.5;
            pos += 1.0;
            if pos >= step {
                mono.push(acc / pos as f32);
                acc = 0.0;
                pos -= step;
            }
        }
        stopped = !keep_going();
        !stopped
    })?;
    if stopped {
        return Err("stopped".into());
    }
    Ok(mono)
}

/// Of the four beats a bar could start on, the one where the bass hits, the harmony changes and the level jumps most.
fn downbeat(frames: &[Frame], fs: f64, first: f64, beat: f64) -> f64 {
    let at = |t: f64| (t * fs) as usize;
    let (mut kicks, mut changes, mut jumps) = ([0f32; 4], [0f32; 4], [0f32; 4]);
    let w = at(beat).max(1);
    let loud = |s: &[Frame]| 10.0 * (s.iter().map(|f| f.bands.iter().sum::<f32>()).sum::<f32>() + 1e-9).log10();
    let mut t = first;
    let mut i = 0;
    while at(t + beat) < frames.len() {
        let n = at(t);
        let near = &frames[n.saturating_sub(1)..(n + 2).min(frames.len())];
        let kick = near.iter().map(|f| f.kick).fold(0.0, f32::max);
        let (a, b) = (&frames[n.saturating_sub(4)..n], &frames[n..(n + 4).min(frames.len())]);
        let mean = |s: &[Frame]| {
            let mut c = [0f32; 12];
            for f in s {
                for k in 0..12 {
                    c[k] += f.chroma[k];
                }
            }
            let t: f32 = c.iter().sum::<f32>().max(1e-9);
            c.map(|x| x / t)
        };
        let (ca, cb) = (mean(a), mean(b));
        let change: f32 = ca.iter().zip(&cb).map(|(x, y)| (x - y).abs()).sum();
        kicks[i % 4] += kick;
        changes[i % 4] += change;
        if n >= w && n + w <= frames.len() {
            jumps[i % 4] += (loud(&frames[n - w..n]) - loud(&frames[n..n + w])).abs();
        }
        t += beat;
        i += 1;
    }
    // Each cue counts against its own mean over the four beats, so none swamps another by its units.
    let mean = |x: &[f32; 4]| x.iter().sum::<f32>().max(1e-9) / 4.0;
    let (km, cm, jm) = (mean(&kicks), mean(&changes), mean(&jumps));
    let score: Vec<f32> = (0..4).map(|k| kicks[k] / km + changes[k] / cm + jumps[k] / jm).collect();
    let best = (0..4).max_by(|&a, &b| score[a].total_cmp(&score[b])).unwrap_or(0);
    first + best as f64 * beat
}

#[derive(Default)]
struct VoiceStats {
    /// Lengths of runs of frames on one steady note.
    steady: Vec<u32>,
    /// Voiced runs begun, and frames voiced.
    syllables: u32,
    voiced: u32,
    /// Spectral centre of the moving part, summed over voiced frames.
    centre: f32,
}

struct BarVoice {
    share: f32,
    forward: u8,
    pitch: u8,
    pitches: Vec<(f32, f32)>,
}

/// The voice in a bar: what moves against the bar's steady spectrum (its median) and has a clear pitch.
fn voice_in(mags: &[Vec<f32>], frames: &[Frame], stats: &mut VoiceStats) -> BarVoice {
    let n = mags.len();
    let none = BarVoice { share: 0.0, forward: 0, pitch: 0, pitches: Vec::new() };
    if n < 4 {
        return none;
    }
    let bin = |hz: f32| (hz * WIN as f32 / RATE as f32).round() as usize;
    let (a, z) = (bin(120.0), bin(3500.0));
    let mut median = vec![0f32; z];
    let mut col = vec![0f32; n];
    for b in a..z {
        for (c, m) in col.iter_mut().zip(mags) {
            *c = m[b];
        }
        median[b] = *col.select_nth_unstable_by(n / 2, f32::total_cmp).1;
    }
    let mut voiced = 0;
    let mut pitches = Vec::new();
    let (mut moving_e, mut all_e) = (0f32, 1e-9f32);
    let (mut run, mut last, mut was) = (0u32, 0f32, false);
    // Each note's harmonics and the points between them as bins, the same for every frame; out of reach is None.
    let reach = |h: f32| Some(bin(h)).filter(|&b| b + 1 < z);
    let notes: Vec<[(Option<usize>, Option<usize>); 8]> = (45..=84)
        .map(|midi| {
            let f0 = 440.0 * ((midi as f32 - 69.0) / 12.0).exp2();
            std::array::from_fn(|k| (reach(f0 * (k + 1) as f32), reach(f0 * ((k + 1) as f32 - 0.5))))
        })
        .collect();
    let (mut res, mut near) = (vec![0f32; z], vec![0f32; z]);
    for (m, f) in mags.iter().zip(frames) {
        for ((r, &m), &md) in res[a..].iter_mut().zip(&m[a..z]).zip(&median[a..]) {
            *r = (m - 1.3 * md).max(0.0);
        }
        for b in 1..z - 1 {
            near[b] = res[b].max(res[b + 1]).max(res[b - 1]);
        }
        let e: f32 = res.iter().map(|r| r * r).sum();
        all_e += f.bands[1] + f.bands[2] * 0.3;
        // A voice: its harmonics stand out of what moves, and the move is no drum's broadband hit.
        let (mut best, mut best_s) = (0f32, 0f32);
        for (midi, harmonics) in (45..=84).zip(&notes) {
            // Harmonics count evenly and the points between them count against, so the octave above, whose
            // in-between points are the true note's odd harmonics, loses.
            let at = |b: Option<usize>| b.map_or(0.0, |b| near[b]);
            let s: f32 = harmonics.iter().map(|&(h, mid)| at(h) - 0.7 * at(mid)).sum();
            if s > best_s {
                (best, best_s) = (midi as f32, s);
            }
        }
        let flat = res.iter().sum::<f32>() / (z - a) as f32;
        let clear = best_s > flat * 24.0 && e > 0.3 * (f.bands[1] + f.bands[2]) && f.kick < f.onset * 0.3;
        if clear {
            voiced += 1;
            moving_e += e;
            pitches.push((best, best_s));
            let c: f32 = res.iter().enumerate().map(|(b, r)| b as f32 * RATE as f32 / WIN as f32 * r).sum::<f32>()
                / res.iter().sum::<f32>().max(1e-9);
            stats.centre += c;
            stats.voiced += 1;
            if !was {
                stats.syllables += 1;
            }
            if was && (best - last).abs() < 0.6 {
                run += 1;
            } else {
                if run > 0 {
                    stats.steady.push(run);
                }
                run = 1;
            }
            last = best;
        } else if run > 0 {
            stats.steady.push(run);
            run = 0;
        }
        was = clear;
    }
    if run > 0 {
        stats.steady.push(run);
    }
    let share = voiced as f32 / n as f32;
    let fwd = 10.0 * (moving_e / all_e).max(1e-6).log10();
    let mut ps: Vec<f32> = pitches.iter().map(|p| p.0).collect();
    ps.sort_unstable_by(f32::total_cmp);
    BarVoice {
        share,
        forward: if share >= SUNG { ((fwd + 30.0) / 30.0 * 100.0).clamp(1.0, 100.0) as u8 } else { 0 },
        pitch: if share >= SUNG { ps[ps.len() / 2] as u8 } else { 0 },
        pitches,
    }
}

fn summarise_voice(pitches: &[(f32, f32)], bars: &[Bar], sung: usize, stats: &VoiceStats, from: VoiceFrom) -> Voice {
    let mut notes = [0f32; 12];
    let mut ps: Vec<f32> = pitches.iter().map(|p| p.0).collect();
    ps.sort_unstable_by(f32::total_cmp);
    for &(p, s) in pitches {
        notes[(p.round() as usize) % 12] += s;
    }
    let most = notes.iter().copied().fold(1e-9, f32::max);
    let pick = |q: f32| ps.get(((ps.len() as f32 - 1.0) * q) as usize).map_or(0, |&p| p as u8);
    let fwd: Vec<u8> = bars.iter().filter(|b| b.forward > 0).map(|b| b.forward).collect();
    let steady = stats.steady.iter().filter(|&&r| r >= 3).map(|&r| r as f32).sum::<f32>()
        / stats.steady.iter().map(|&r| r as f32).sum::<f32>().max(1.0);
    let seconds = sung as f32 * bars.get(1).map_or(2.0, |b| (b.start - bars[0].start) as f32);
    let rate = stats.syllables as f32 / seconds.max(1.0);
    let delivery = match (sung, steady, rate) {
        (0, _, _) => Delivery::None,
        (_, s, _) if s >= 0.45 => Delivery::Sung,
        (_, _, r) if r >= 2.5 => Delivery::Rapped,
        _ => Delivery::Spoken,
    };
    Voice {
        from,
        share: (sung * 100 / bars.len().max(1)) as u8,
        low: pick(0.1),
        centre: pick(0.5),
        high: pick(0.9),
        notes: notes.map(|n| (n / most * 255.0) as u8),
        bright: (stats.centre / stats.voiced.max(1) as f32 / 10.0).min(255.0) as u8,
        forward: fwd.iter().map(|&f| u32::from(f)).sum::<u32>().checked_div(fwd.len() as u32).unwrap_or(0) as u8,
        delivery,
    }
}

fn peaks(x: &[f32]) -> usize {
    let mean = x.iter().sum::<f32>() / x.len().max(1) as f32;
    (1..x.len().saturating_sub(1)).filter(|&i| x[i] > x[i - 1] && x[i] >= x[i + 1] && x[i] > mean * 1.5).count()
}

/// The price of one more section and of a length not a multiple of four bars, against the spread of the bars'
/// standardised features within a section.
const PER_SECTION: f32 = 14.0;
const ODD_LENGTH: f32 = 25.0;

fn sections(feats: &[Vec<f32>], bars: &[Bar], first: f64, bar_len: f64) -> Vec<Section> {
    let n = feats.len();
    let d = feats[0].len();
    let mut z = feats.to_vec();
    for k in 0..d {
        let mean = z.iter().map(|f| f[k]).sum::<f32>() / n as f32;
        let sd = (z.iter().map(|f| (f[k] - mean).powi(2)).sum::<f32>() / n as f32).sqrt().max(0.05);
        for f in &mut z {
            f[k] = (f[k] - mean) / sd;
        }
    }
    // Prefix sums, so a section's spread costs the same whatever its length.
    let mut s1 = vec![vec![0f32; d]; n + 1];
    let mut s2 = vec![0f32; n + 1];
    for i in 0..n {
        for k in 0..d {
            s1[i + 1][k] = s1[i][k] + z[i][k];
        }
        s2[i + 1] = s2[i] + z[i].iter().map(|x| x * x).sum::<f32>();
    }
    let cost = |a: usize, b: usize| {
        let len = (b - a) as f32;
        let mean2: f32 = (0..d).map(|k| (s1[b][k] - s1[a][k]).powi(2)).sum::<f32>() / len;
        s2[b] - s2[a] - mean2 + PER_SECTION + if (b - a) % 4 != 0 || a % 4 != 0 { ODD_LENGTH } else { 0.0 }
    };
    let mut best = vec![f32::MAX; n + 1];
    let mut from = vec![0usize; n + 1];
    best[0] = 0.0;
    for b in 1..=n {
        for len in 1..=32.min(b) {
            let a = b - len;
            // Only the first and last section may be shorter than four bars: a pickup or a tail.
            if len < 4 && a != 0 && b != n {
                continue;
            }
            if best[a] < f32::MAX {
                let c = best[a] + cost(a, b);
                if c < best[b] {
                    (best[b], from[b]) = (c, a);
                }
            }
        }
    }
    let mut cuts = vec![n];
    while let Some(&b) = cuts.last().filter(|&&b| b > 0) {
        cuts.push(from[b]);
    }
    cuts.reverse();
    let spans: Vec<(usize, usize)> = cuts.windows(2).map(|w| (w[0], w[1])).collect();
    // Repetition: sections whose bars line up in tone and timbre.
    let alike = |(a0, a1): (usize, usize), (b0, b1): (usize, usize)| {
        let len = (a1 - a0).min(b1 - b0);
        let mut dist = 0.0;
        for i in 0..len {
            dist += z[a0 + i].iter().zip(&z[b0 + i]).map(|(x, y)| (x - y).powi(2)).sum::<f32>();
        }
        (dist / (len * d) as f32).sqrt()
    };
    let mut group = vec![usize::MAX; spans.len()];
    let mut groups = 0;
    for i in 0..spans.len() {
        if group[i] != usize::MAX {
            continue;
        }
        group[i] = groups;
        for j in i + 1..spans.len() {
            if group[j] == usize::MAX && alike(spans[i], spans[j]) < 0.75 {
                group[j] = groups;
            }
        }
        groups += 1;
    }
    let mean = |(a, b): (usize, usize), f: &dyn Fn(&Bar) -> f32| bars[a..b].iter().map(f).sum::<f32>() / (b - a) as f32;
    let level: Vec<f32> = spans.iter().map(|&s| mean(s, &|b| f32::from(b.level))).collect();
    let bass: Vec<f32> = spans.iter().map(|&s| mean(s, &|b| f32::from(b.bands[0]))).collect();
    let vocal: Vec<f32> = spans.iter().map(|&s| mean(s, &|b| f32::from(b.vocal))).collect();
    let size = |g: usize| group.iter().filter(|&&x| x == g).count();
    let glevel = |g: usize| {
        let m: Vec<f32> = (0..spans.len()).filter(|&i| group[i] == g).map(|i| level[i]).collect();
        m.iter().sum::<f32>() / m.len() as f32
    };
    let top = (0..groups).filter(|&g| size(g) >= 2).max_by(|&a, &b| glevel(a).total_cmp(&glevel(b)));
    let top =
        top.unwrap_or_else(|| group[(0..spans.len()).max_by(|&a, &b| level[a].total_cmp(&level[b])).unwrap_or(0)]);
    let peak = glevel(top);
    let mut sorted_bass = bass.clone();
    sorted_bass.sort_unstable_by(f32::total_cmp);
    let mid_bass = sorted_bass[sorted_bass.len() / 2];
    let last = spans.len() - 1;
    let (lo, hi) = (level.iter().copied().fold(100.0, f32::min), level.iter().copied().fold(0.0, f32::max));
    let mut out: Vec<Section> = Vec::new();
    for (i, &(a, b)) in spans.iter().enumerate() {
        let repeated = size(group[i]) >= 2;
        let (kind, sure) = if group[i] == top {
            let k = if vocal[i] < 25.0 { PhraseKind::Drop } else { PhraseKind::Chorus };
            (k, if repeated { 85 } else { 55 })
        } else if i == 0 && level[i] < peak - 3.0 {
            (PhraseKind::Intro, 80)
        } else if i == last && i > 0 && level[i] < peak - 3.0 {
            (PhraseKind::Outro, 80)
        } else if bass[i] < mid_bass - 12.0 {
            (PhraseKind::Breakdown, 70)
        } else if i < last && group[i + 1] == top && !repeated && bars[b - 1].level > bars[a].level + 2 {
            (PhraseKind::Build, 60)
        } else {
            (PhraseKind::Verse, if repeated { 70 } else { 45 })
        };
        out.push(Section {
            bar: a as u32,
            bars: (b - a) as u32,
            start: first + a as f64 * bar_len,
            end: first + b as f64 * bar_len,
            kind,
            sure,
            group: group[i].min(255) as u8,
            energy: 1 + ((level[i] - lo) / (hi - lo).max(1.0) * 9.0).round() as u8,
            vocal: vocal[i].round() as u8,
        });
    }
    out
}

/// Bars with a beat and no forward voice, from the start in and from the end out, and unsung breakdowns as exits.
fn doors(bars: &[Bar], sections: &[Section]) -> Vec<Door> {
    let quiet = |b: &Bar| b.forward < SOFT_VOICE;
    let beat = |b: &Bar| b.bands[0] > 35;
    let mut out = Vec::new();
    let lead = bars.iter().take_while(|b| quiet(b) && beat(b)).count();
    let lead = if lead == 0 { bars.iter().take_while(|b| quiet(b)).count().min(8) } else { lead };
    // A door is the song's own edge part, not a whole song with nobody singing.
    let edge = |s: Option<&Section>, kind: PhraseKind| s.filter(|s| s.kind == kind).map_or(16, |s| s.bars as usize);
    let lead = lead.min(edge(sections.first(), PhraseKind::Intro));
    if lead > 0 {
        let voice = bars[..lead].iter().map(|b| b.forward).max().unwrap_or(0);
        out.push(Door { bar: 0, bars: lead as u32, out: false, voice });
    }
    let tail = bars.iter().rev().take_while(|b| quiet(b)).count().min(edge(sections.last(), PhraseKind::Outro));
    if tail > 0 {
        let at = bars.len() - tail;
        let voice = bars[at..].iter().map(|b| b.forward).max().unwrap_or(0);
        out.push(Door { bar: at as u32, bars: tail as u32, out: true, voice });
    }
    for s in sections.iter().filter(|s| s.kind == PhraseKind::Breakdown) {
        let r = s.bar as usize..(s.bar + s.bars) as usize;
        if s.bars >= 4 && bars[r.clone()].iter().all(quiet) && (s.bar + s.bars) as usize != bars.len() {
            let voice = bars[r].iter().map(|b| b.forward).max().unwrap_or(0);
            out.push(Door { bar: s.bar, bars: s.bars, out: true, voice });
        }
    }
    out
}

/// Whole 4, 8 and 16 bars whose end flows back into their start: the bar after the loop is like its first.
fn loops(feats: &[Vec<f32>], bars: &[Bar], sections: &[Section]) -> Vec<Loop> {
    let n = feats.len();
    let d = feats[0].len();
    let sd: Vec<f32> = (0..d)
        .map(|k| {
            let m = feats.iter().map(|f| f[k]).sum::<f32>() / n as f32;
            (feats.iter().map(|f| (f[k] - m).powi(2)).sum::<f32>() / n as f32).sqrt().max(0.05)
        })
        .collect();
    let dist = |a: usize, b: usize| {
        ((0..d).map(|k| ((feats[a][k] - feats[b][k]) / sd[k]).powi(2)).sum::<f32>() / d as f32).sqrt()
    };
    let mut found = Vec::new();
    for s in sections {
        for len in [4u32, 8, 16] {
            let mut at = s.bar;
            while at + len <= s.bar + s.bars && ((at + len) as usize) < n {
                let (a, e) = (at as usize, (at + len) as usize);
                let level = (i32::from(bars[a].level) - i32::from(bars[e].level)).unsigned_abs() as f32;
                let seam = (100.0 - dist(a, e) * 60.0 - level * 4.0).clamp(0.0, 100.0) as u8;
                let sung = bars[a..e].iter().any(|b| b.vocal >= (SUNG * 100.0) as u8);
                found.push(Loop { bar: at, bars: len, seam, sung });
                at += 4;
            }
        }
    }
    found.sort_by(|a, b| b.seam.cmp(&a.seam).then(a.bar.cmp(&b.bar)));
    found.retain(|l| l.seam >= 60);
    found.truncate(12);
    found
}

/// The map as text, a line a field, so a kept map can be read by eye.
pub fn write(m: &SongMap) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let key = m.key.map_or("-".into(), |k| format!("{}{}", k.tonic, if k.minor { "m" } else { "" }));
    let _ = writeln!(s, "songmap {} {}", m.version, u8::from(m.guessed));
    let _ = writeln!(
        s,
        "song {} {:.4} {:.3} {key} {} {}",
        m.bpm,
        m.downbeat,
        m.duration,
        m.loudness.map_or("-".into(), |l| format!("{l:.1}")),
        m.energy
    );
    let v = &m.voice;
    let notes: Vec<String> = v.notes.iter().map(u8::to_string).collect();
    let from = if v.from == VoiceFrom::Network { "net" } else { "guess" };
    let _ = writeln!(
        s,
        "voice {from} {} {} {} {} {} {} {} {}",
        v.share,
        v.low,
        v.centre,
        v.high,
        v.bright,
        v.forward,
        v.delivery.name(),
        notes.join(",")
    );
    let _ = writeln!(s, "mood {} {} {}", m.mood.bright, m.mood.dynamic, m.mood.dense);
    for b in &m.bars {
        let _ = writeln!(
            s,
            "bar {:.4} {} {} {} {} {} {} {} {}",
            b.start, b.level, b.energy, b.vocal, b.forward, b.pitch, b.bands[0], b.bands[1], b.bands[2]
        );
    }
    for x in &m.sections {
        let _ = writeln!(
            s,
            "section {} {} {} {} {} {} {}",
            x.bar,
            x.bars,
            x.kind.name(),
            x.sure,
            x.group,
            x.energy,
            x.vocal
        );
    }
    for x in &m.doors {
        let _ = writeln!(s, "door {} {} {} {}", x.bar, x.bars, u8::from(x.out), x.voice);
    }
    for x in &m.loops {
        let _ = writeln!(s, "loop {} {} {} {}", x.bar, x.bars, x.seam, u8::from(x.sung));
    }
    s
}

pub fn read(text: &str) -> Option<SongMap> {
    let mut lines = text.lines();
    let mut head = lines.next()?.split(' ');
    (head.next()? == "songmap").then_some(())?;
    let version: u32 = head.next()?.parse().ok()?;
    let mut m = SongMap::guess(0.0, None, 0.0);
    m.version = version;
    m.guessed = head.next()? == "1";
    for line in lines {
        let f: Vec<&str> = line.split(' ').collect();
        let n = |i: usize| f.get(i).and_then(|x| x.parse::<f64>().ok());
        let u = |i: usize| n(i).map_or(0, |x| x as u32);
        let b = |i: usize| u(i).min(255) as u8;
        match f[0] {
            "song" => {
                m.bpm = n(1)? as f32;
                m.downbeat = n(2)?;
                m.duration = n(3)?;
                m.key = f.get(4).and_then(|k| {
                    let (t, minor) = k.strip_suffix('m').map_or((*k, false), |t| (t, true));
                    t.parse::<u8>().ok().filter(|t| *t < 12).map(|tonic| Key { tonic, minor })
                });
                m.loudness = n(5).map(|l| l as f32);
                m.energy = b(6);
            }
            "voice" => {
                let mut notes = [0u8; 12];
                for (o, x) in notes.iter_mut().zip(f.get(9).unwrap_or(&"").split(',')) {
                    *o = x.parse().unwrap_or(0);
                }
                m.voice = Voice {
                    from: if f[1] == "net" { VoiceFrom::Network } else { VoiceFrom::Guess },
                    share: b(2),
                    low: b(3),
                    centre: b(4),
                    high: b(5),
                    bright: b(6),
                    forward: b(7),
                    delivery: Delivery::from_name(f.get(8).unwrap_or(&"")),
                    notes,
                };
            }
            "mood" => m.mood = Mood { bright: b(1), dynamic: b(2), dense: b(3) },
            "bar" => m.bars.push(Bar {
                start: n(1)?,
                level: b(2),
                energy: b(3),
                vocal: b(4),
                forward: b(5),
                pitch: b(6),
                bands: [b(7), b(8), b(9)],
            }),
            "section" => {
                let (bar, bars) = (u(1), u(2));
                let bl = m.bar_seconds();
                m.sections.push(Section {
                    bar,
                    bars,
                    start: m.downbeat + f64::from(bar) * bl,
                    end: m.downbeat + f64::from(bar + bars) * bl,
                    kind: PhraseKind::from_name(f.get(3)?)?,
                    sure: b(4),
                    group: b(5),
                    energy: b(6),
                    vocal: b(7),
                });
            }
            "door" => m.doors.push(Door { bar: u(1), bars: u(2), out: u(3) == 1, voice: b(4) }),
            "loop" => m.loops.push(Loop { bar: u(1), bars: u(2), seam: b(3), sung: u(4) == 1 }),
            _ => {}
        }
    }
    Some(m)
}

/// The map in a few lines for a person to read.
pub fn describe(m: &SongMap) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let key = m.key.map_or("?".into(), |k| k.name());
    let _ = writeln!(
        s,
        "{:.1} bpm, first bar at {:.2} s, key {key}, energy {}/100, {} bars{}",
        m.bpm,
        m.downbeat,
        m.energy,
        m.bars.len(),
        if m.guessed { " (guessed)" } else { "" }
    );
    for x in &m.sections {
        let _ = writeln!(
            s,
            "  bars {:>3}-{:<3} {:>6.1}-{:<6.1} s {:<9} sure {:>2}% group {} energy {:>2} sung {:>3}%",
            x.bar,
            x.bar + x.bars,
            x.start,
            x.end,
            x.kind.name(),
            x.sure,
            x.group,
            x.energy,
            x.vocal
        );
    }
    for d in &m.doors {
        let way = if d.out { "out" } else { "in" };
        let _ = writeln!(s, "  mix {way} at bar {} for {} bars, voice {}", d.bar, d.bars, d.voice);
    }
    for l in &m.loops {
        let _ = writeln!(s, "  loop bars {}+{} seam {}{}", l.bar, l.bars, l.seam, if l.sung { " sung" } else { "" });
    }
    let v = &m.voice;
    let _ = writeln!(
        s,
        "  voice ({:?}): {}% of bars, {} register (notes {}-{} centre {}), {} tone, forward {}, {}",
        v.from,
        v.share,
        v.register(),
        v.low,
        v.high,
        v.centre,
        v.tone(),
        v.forward,
        v.delivery.name()
    );
    let _ = writeln!(
        s,
        "  mood: bright {}, dynamic {}, onsets {:.1}/s",
        m.mood.bright,
        m.mood.dynamic,
        f32::from(m.mood.dense) / 10.0
    );
    s
}

#[cfg(test)]
#[path = "songmap_score.rs"]
mod score;

#[cfg(any(test, feature = "test-songs"))]
#[cfg_attr(not(test), allow(dead_code))]
pub mod tests {
    use super::*;

    /// What plays in a synthesised part: drums, bass, chords, and a voice at a MIDI note.
    #[derive(Clone, Copy)]
    pub struct Part {
        pub bars: usize,
        pub drums: bool,
        pub bass: bool,
        pub chords: u8,
        pub voice: Option<u8>,
        pub voice_gain: f32,
    }

    pub fn part(bars: usize, drums: bool, bass: bool, chords: u8, voice: Option<u8>) -> Part {
        Part { bars, drums, bass, chords, voice, voice_gain: 0.25 }
    }

    /// A song at 120 bpm (a bar is two seconds) made of `parts`, mono at [`RATE`].
    pub fn song(parts: &[Part]) -> Vec<f32> {
        let r = RATE as f32;
        let bar = (2.0 * r) as usize;
        let total: usize = parts.iter().map(|p| p.bars).sum::<usize>() * bar;
        let mut out = vec![0f32; total];
        let mut seed = 1u32;
        let mut noise = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 * 2.0 - 1.0
        };
        // Chords in A minor: two progressions for verse and chorus.
        let progs: [[[u8; 3]; 4]; 2] = [
            [[57, 60, 64], [53, 57, 60], [48, 52, 55], [55, 59, 62]],
            [[53, 57, 60], [55, 59, 62], [57, 60, 64], [52, 56, 59]],
        ];
        let melody = [0i32, 3, 5, 7, 5, 3, 0, -2];
        let mut at = 0;
        let mut phase = [0f32; 12];
        for p in parts {
            for b in 0..p.bars {
                let prog = progs[usize::from(p.chords.saturating_sub(1)).min(1)];
                let chord = prog[b % 4];
                for i in 0..bar {
                    let t = i as f32 / r;
                    let beat_t = t % 0.5;
                    let n = at + b * bar + i;
                    let mut x = 0.0;
                    if p.drums {
                        x += (std::f32::consts::TAU * (50.0 + 80.0 * (-beat_t * 30.0).exp()) * beat_t).sin()
                            * (-beat_t * 12.0).exp()
                            * 0.6;
                        let off = (t + 0.25) % 0.5;
                        x += noise() * (-off * 60.0).exp() * 0.08;
                    }
                    let hz = |m: f32| 440.0 * ((m - 69.0) / 12.0).exp2();
                    if p.bass {
                        x += (std::f32::consts::TAU * hz(f32::from(chord[0]) - 24.0) * t).sin() * 0.3;
                    }
                    if p.chords > 0 {
                        for (k, &m) in chord.iter().enumerate() {
                            phase[k] += std::f32::consts::TAU * hz(f32::from(m)) / r;
                            x += phase[k].sin() * 0.06;
                        }
                    }
                    if let Some(v) = p.voice {
                        // A note each half beat with a slight vibrato, through vowel formants.
                        let step = ((b * 8) as f32 + t / 0.25).floor() as usize;
                        let m = f32::from(v) + melody[step % 8] as f32 + 0.15 * (t * 33.0).sin();
                        let f0 = hz(m);
                        phase[11] += std::f32::consts::TAU * f0 / r;
                        let gate = if (t % 0.25) < 0.21 { 1.0 } else { 0.0 };
                        let mut y = 0.0;
                        for k in 1..=12 {
                            let fk = f0 * k as f32;
                            let form = [(700.0, 130.0), (1200.0, 150.0), (2600.0, 250.0)]
                                .iter()
                                .map(|&(c, w): &(f32, f32)| (-((fk - c) / w).powi(2)).exp())
                                .sum::<f32>()
                                + 0.15;
                            y += (phase[11] * k as f32).sin() * form / k as f32;
                        }
                        x += y * p.voice_gain * gate;
                    }
                    out[n] = x;
                }
            }
            at += p.bars * bar;
        }
        out
    }

    fn known() -> Known {
        Known { grid: Some((120.0, 0.0)), downbeat_sure: true, ..Known::default() }
    }

    fn pop() -> Vec<Part> {
        vec![
            part(8, true, false, 0, None),
            part(8, true, true, 1, Some(62)),
            part(8, true, true, 2, Some(69)),
            part(8, true, true, 1, Some(62)),
            part(8, true, true, 2, Some(69)),
            part(8, false, false, 1, None),
            part(8, true, true, 2, Some(69)),
            part(8, true, false, 0, None),
        ]
    }

    #[cfg_attr(miri, ignore = "times its wait on the wall clock, which Miri runs far slower")]
    #[test]
    fn the_tempo_finder_ends_on_onsets_whose_peak_does_not_bend_down() {
        // A rising ramp repeats best at the shortest lag, its neighbours bending up: the old fraction there was
        // huge, the tempo negative, and the folding into 85-175 bpm never ended.
        let fs = f64::from(RATE) / HOP as f64;
        let shapes: Vec<Vec<f32>> = vec![
            (0..4000).map(|i| i as f32).collect(),
            (0..4000).map(|i| (4000 - i) as f32).collect(),
            (0..4000).map(|i| ((i * i) % 7919) as f32).collect(),
            vec![0.0; 4000],
        ];
        for (n, x) in shapes.into_iter().enumerate() {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(super::tempo(&x, fs));
            });
            let got = rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap_or_else(|_| panic!("shape {n} spun"));
            if let Some((bpm, _)) = got {
                assert!((85.0..=175.0).contains(&bpm), "shape {n}: {bpm}");
            }
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_pop_song_is_mapped_back_to_its_parts() {
        let m = map(&song(&pop()), &known()).unwrap();
        eprintln!("{}", describe(&m));
        let cuts: Vec<u32> = m.sections.iter().map(|s| s.bar).collect();
        for want in [8, 16, 24, 32, 40, 48, 56] {
            assert!(cuts.iter().any(|&c| c.abs_diff(want) <= 1), "no cut near bar {want}: {cuts:?}");
        }
        let kind_at = |bar: u32| m.sections.iter().find(|s| s.bar <= bar && bar < s.bar + s.bars).unwrap().kind;
        assert_eq!(kind_at(2), PhraseKind::Intro);
        assert_eq!(kind_at(20), PhraseKind::Chorus);
        assert_eq!(kind_at(36), PhraseKind::Chorus);
        assert_eq!(kind_at(12), PhraseKind::Verse);
        assert_eq!(kind_at(44), PhraseKind::Breakdown);
        assert_eq!(kind_at(60), PhraseKind::Outro);
        // Mixing in over the drums-only intro, out over the drums-only outro.
        assert!(m.doors.iter().any(|d| !d.out && d.bar == 0 && d.bars.abs_diff(8) <= 1), "{:?}", m.doors);
        assert!(m.doors.iter().any(|d| d.out && d.bar.abs_diff(56) <= 1), "{:?}", m.doors);
        assert!(!m.loops.is_empty());
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_voice_is_found_with_its_register_and_level() {
        let m = map(&song(&pop()), &known()).unwrap();
        let sung = |r: std::ops::Range<usize>| m.bars[r].iter().filter(|b| b.vocal >= 30).count();
        assert!(sung(8..40) >= 28, "verses and choruses sung: {}", sung(8..40));
        assert!(sung(0..8) + sung(40..48) + sung(56..63) <= 2, "unsung parts heard as sung");
        // The lead sits on notes 62 to 76 around 66: a middle register.
        assert!((60..=72).contains(&m.voice.centre), "centre {}", m.voice.centre);
        assert_eq!(m.voice.register(), "middle");
        assert_eq!(m.voice.delivery, Delivery::Sung);
        // Sung in A minor, its notes fit that key better than a clashing one.
        let am = Key { tonic: 9, minor: true };
        assert!(m.voice.fits(am) > m.voice.fits(Key { tonic: 1, minor: true }) + 0.2);
        // A softer voice is heard as further back.
        let mut soft = pop();
        for p in &mut soft {
            p.voice_gain = 0.08;
        }
        let s = map(&song(&soft), &known()).unwrap();
        assert!(s.voice.forward + 10 < m.voice.forward, "soft {} loud {}", s.voice.forward, m.voice.forward);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_club_track_has_its_drop_and_long_doors() {
        let parts = vec![
            part(16, true, false, 0, None),
            part(16, true, true, 2, None),
            part(8, false, false, 1, None),
            part(16, true, true, 2, None),
            part(16, true, false, 0, None),
        ];
        let m = map(&song(&parts), &known()).unwrap();
        eprintln!("{}", describe(&m));
        let kind_at = |bar: u32| m.sections.iter().find(|s| s.bar <= bar && bar < s.bar + s.bars).unwrap().kind;
        assert_eq!(kind_at(20), PhraseKind::Drop);
        assert_eq!(kind_at(44), PhraseKind::Drop);
        assert_eq!(kind_at(34), PhraseKind::Breakdown);
        assert_eq!(m.voice.share, 0);
        assert!(m.doors.iter().any(|d| !d.out && d.bars >= 15));
        assert!(m.doors.iter().any(|d| d.out && d.bars >= 15));
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_map_is_kept_as_text_and_read_back() {
        let m = map(&song(&pop()), &Known { key: Some(Key { tonic: 9, minor: true }), ..known() }).unwrap();
        let back = read(&write(&m)).unwrap();
        assert_eq!(back.sections.len(), m.sections.len());
        assert_eq!(back.bars.len(), m.bars.len());
        assert_eq!(back.key, m.key);
        assert_eq!(back.voice.delivery, m.voice.delivery);
        assert_eq!(back.doors, m.doors);
        assert_eq!(back.loops, m.loops);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_kept_guessed_or_old_map_is_made_again() {
        let guess = read(&write(&SongMap::guess(124.0, None, 200.0))).unwrap();
        assert_eq!(stale(&guess), Some("was only guessed from the title"));
        let mut heard = map(&song(&pop()), &known()).unwrap();
        assert_eq!(stale(&read(&write(&heard)).unwrap()), None);
        heard.version = VERSION - 1;
        assert_eq!(stale(&read(&write(&heard)).unwrap()), Some("is of an older finder"));
    }

    #[test]
    fn a_refusal_holds_only_for_this_finder() {
        assert!(refusal_holds(&VERSION.to_string()));
        assert!(!refusal_holds(&(VERSION - 1).to_string()));
        assert!(!refusal_holds(""));
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_downbeat_is_found_when_not_told() {
        let mut parts = pop();
        parts.insert(0, part(1, true, true, 1, None));
        let mut s = song(&parts);
        // Start a beat late: the first whole bar then begins three beats in.
        s.drain(..(RATE / 2) as usize);
        let m = map(&s, &Known { grid: Some((120.0, 0.0)), ..Known::default() }).unwrap();
        assert!((m.downbeat - 1.5).abs() < 0.06, "downbeat {}", m.downbeat);
        let t = map(&s, &Known::default()).unwrap();
        assert!((t.bpm - 120.0).abs() < 1.0, "tempo {}", t.bpm);
    }

    /// [`spectra`] as first written, to hold the faster one to.
    fn spectra_before(mono: &[f32]) -> Option<(Vec<Vec<f32>>, Vec<Frame>)> {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(WIN);
        let window: Vec<f32> =
            (0..WIN).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WIN as f32).cos()).collect();
        let (mut input, mut out) = (fft.make_input_vec(), fft.make_output_vec());
        let hz = |b: usize| b as f32 * RATE as f32 / WIN as f32;
        let band_of = |b: usize| {
            if hz(b) < 150.0 {
                0
            } else if hz(b) < 2000.0 {
                1
            } else {
                2
            }
        };
        let class: Vec<Option<usize>> = (0..BINS)
            .map(|b| {
                let f = hz(b);
                (80.0..2000.0)
                    .contains(&f)
                    .then(|| ((12.0 * (f / 440.0).log2() + 69.0).round() as i32).rem_euclid(12) as usize)
            })
            .collect();
        let count = (mono.len() - WIN) / HOP;
        let mut mags: Vec<Vec<f32>> = Vec::with_capacity(count);
        let mut frames = Vec::with_capacity(count);
        let mut prev = vec![0f32; BINS];
        for n in 0..count {
            for (i, x) in input.iter_mut().enumerate() {
                *x = mono[n * HOP + i] * window[i];
            }
            fft.process(&mut input, &mut out).ok()?;
            let mag: Vec<f32> = out.iter().map(|c| c.norm()).collect();
            let mut f = Frame { bands: [0.0; 3], chroma: [0.0; 12], kick: 0.0, onset: 0.0, centroid: 0.0 };
            let (mut num, mut den) = (0.0, 1e-9);
            for b in 1..BINS {
                let p = mag[b] * mag[b];
                f.bands[band_of(b)] += p;
                if let Some(c) = class[b] {
                    f.chroma[c] += mag[b];
                }
                let rise = (mag[b] - prev[b]).max(0.0);
                f.onset += rise;
                if hz(b) < 150.0 {
                    f.kick += rise;
                }
                num += hz(b) * p;
                den += p;
            }
            f.centroid = num / den;
            prev.clone_from(&mag);
            mags.push(mag);
            frames.push(f);
        }
        Some((mags, frames))
    }

    /// [`voice_in`] as first written, one harmonic's bin at a time, to hold the faster one to.
    fn voice_in_before(mags: &[Vec<f32>], frames: &[Frame], stats: &mut VoiceStats) -> BarVoice {
        let n = mags.len();
        let none = BarVoice { share: 0.0, forward: 0, pitch: 0, pitches: Vec::new() };
        if n < 4 {
            return none;
        }
        let bin = |hz: f32| (hz * WIN as f32 / RATE as f32).round() as usize;
        let (a, z) = (bin(120.0), bin(3500.0));
        let mut median = vec![0f32; z];
        let mut col = vec![0f32; n];
        for b in a..z {
            for (c, m) in col.iter_mut().zip(mags) {
                *c = m[b];
            }
            col.sort_unstable_by(f32::total_cmp);
            median[b] = col[n / 2];
        }
        let mut voiced = 0;
        let mut pitches = Vec::new();
        let (mut moving_e, mut all_e) = (0f32, 1e-9f32);
        let (mut run, mut last, mut was) = (0u32, 0f32, false);
        for (m, f) in mags.iter().zip(frames) {
            let res: Vec<f32> = (0..z).map(|b| if b < a { 0.0 } else { (m[b] - 1.3 * median[b]).max(0.0) }).collect();
            let e: f32 = res.iter().map(|r| r * r).sum();
            all_e += f.bands[1] + f.bands[2] * 0.3;
            // A voice: its harmonics stand out of what moves, and the move is no drum's broadband hit.
            let (mut best, mut best_s) = (0f32, 0f32);
            for midi in 45..=84 {
                let f0 = 440.0 * ((midi as f32 - 69.0) / 12.0).exp2();
                // Harmonics count evenly and the points between them count against, so the octave above, whose
                // in-between points are the true note's odd harmonics, loses.
                let at = |h: f32| {
                    let b = bin(f0 * h);
                    if b + 1 >= z { 0.0 } else { res[b].max(res[b + 1]).max(res[b - 1]) }
                };
                let s: f32 = (1..=8).map(|k| at(k as f32) - 0.7 * at(k as f32 - 0.5)).sum();
                if s > best_s {
                    (best, best_s) = (midi as f32, s);
                }
            }
            let flat = res.iter().sum::<f32>() / (z - a) as f32;
            let clear = best_s > flat * 24.0 && e > 0.3 * (f.bands[1] + f.bands[2]) && f.kick < f.onset * 0.3;
            if clear {
                voiced += 1;
                moving_e += e;
                pitches.push((best, best_s));
                let c: f32 = res.iter().enumerate().map(|(b, r)| b as f32 * RATE as f32 / WIN as f32 * r).sum::<f32>()
                    / res.iter().sum::<f32>().max(1e-9);
                stats.centre += c;
                stats.voiced += 1;
                if !was {
                    stats.syllables += 1;
                }
                if was && (best - last).abs() < 0.6 {
                    run += 1;
                } else {
                    if run > 0 {
                        stats.steady.push(run);
                    }
                    run = 1;
                }
                last = best;
            } else if run > 0 {
                stats.steady.push(run);
                run = 0;
            }
            was = clear;
        }
        if run > 0 {
            stats.steady.push(run);
        }
        let share = voiced as f32 / n as f32;
        let fwd = 10.0 * (moving_e / all_e).max(1e-6).log10();
        let mut ps: Vec<f32> = pitches.iter().map(|p| p.0).collect();
        ps.sort_unstable_by(f32::total_cmp);
        BarVoice {
            share,
            forward: if share >= SUNG { ((fwd + 30.0) / 30.0 * 100.0).clamp(1.0, 100.0) as u8 } else { 0 },
            pitch: if share >= SUNG { ps[ps.len() / 2] as u8 } else { 0 },
            pitches,
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_spectra_and_voice_are_the_same_bits_as_first_written() {
        let mono = song(&pop());
        let (mags, frames) = spectra(&mono).unwrap();
        let (want_mags, want_frames) = spectra_before(&mono).unwrap();
        assert_eq!(mags, want_mags);
        let cues = |f: &Frame| [f.bands.to_vec(), f.chroma.to_vec(), vec![f.kick, f.onset, f.centroid]].concat();
        for (f, w) in frames.iter().zip(&want_frames) {
            assert_eq!(
                cues(f).iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                cues(w).iter().map(|x| x.to_bits()).collect::<Vec<_>>()
            );
        }
        let (mut stats, mut want_stats) = (VoiceStats::default(), VoiceStats::default());
        for len in [3, 40, 43, 90] {
            for at in (0..frames.len() - len).step_by(len) {
                let (v, w) = (
                    voice_in(&mags[at..at + len], &frames[at..at + len], &mut stats),
                    voice_in_before(&mags[at..at + len], &frames[at..at + len], &mut want_stats),
                );
                assert_eq!((v.share.to_bits(), v.forward, v.pitch), (w.share.to_bits(), w.forward, w.pitch));
                assert_eq!(v.pitches, w.pitches);
            }
        }
        assert!(want_stats.voiced > 0, "the song has a voice to find");
        assert_eq!(
            (stats.steady, stats.syllables, stats.voiced),
            (want_stats.steady, want_stats.syllables, want_stats.voiced)
        );
        assert_eq!(stats.centre.to_bits(), want_stats.centre.to_bits());
    }

    /// Maps the file named by `SONGMAP_FILE` and prints the map; timed after the decode.
    #[test]
    #[ignore]
    fn maps_a_real_song() {
        let path = std::env::var("SONGMAP_FILE").expect("SONGMAP_FILE");
        let t = std::time::Instant::now();
        let m = map_file(Path::new(&path), || true).unwrap();
        eprintln!("decode and map {} ms", t.elapsed().as_millis());
        let audio = crate::decode::decode(Path::new(&path)).unwrap();
        let rate = audio.sample_rate;
        let step = f64::from(rate) / f64::from(RATE);
        let mono: Vec<f32> = (0..(audio.len() as f64 / step) as usize)
            .map(|i| {
                let f = audio.frame((i as f64 * step) as usize);
                (f[0] + f[1]) * 0.5
            })
            .collect();
        let k =
            Known { grid: Some((f64::from(m.bpm), m.downbeat)), downbeat_sure: true, key: m.key, ..Known::default() };
        let t = std::time::Instant::now();
        let again = map(&mono, &k).unwrap();
        eprintln!("map alone {} ms for {:.0} s", t.elapsed().as_millis(), m.duration);
        eprintln!("{}", describe(&again));
    }
    /// Where one map's time goes, on the song named by DJSUGAR_MAP_BENCH: decode, key, the map itself.
    #[test]
    #[ignore]
    fn where_a_maps_time_goes() {
        let Ok(song) = std::env::var("DJSUGAR_MAP_BENCH") else { return };
        let path = std::path::Path::new(&song);
        let t = std::time::Instant::now();
        let mono = mono_of(path, || true).unwrap();
        let decode = t.elapsed();
        let t = std::time::Instant::now();
        let mut k = crate::key::KeyDetector::new(f64::from(RATE));
        for &x in &mono {
            k.push(x);
        }
        let key = k.key();
        let keyed = t.elapsed();
        let t = std::time::Instant::now();
        let m = map(&mono, &Known { key, ..Known::default() }).unwrap();
        let mapped = t.elapsed();
        println!(
            "map bench: {:.0} s song, decode {} ms, key {} ms, map {} ms, {} sections",
            m.duration,
            decode.as_millis(),
            keyed.as_millis(),
            mapped.as_millis(),
            m.sections.len()
        );
    }
}
