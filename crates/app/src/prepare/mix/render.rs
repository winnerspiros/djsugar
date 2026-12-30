//! Plays a mix block by block, as fast as the CPU allows, with no audio device: the export and the preview pull
//! from it. Songs and their stems are decoded once, tempo and key change through the engine's stretch, EQ and filter
//! are the engine's isolator and sweep filter; the level is left to the caller's limiter.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Arc;

use djsugar_engine::dsp::{Isolator, SweepFilter};
use djsugar_engine::stretch::Stretch;

use super::check::{Songs, clip_bars, source_seconds};
use super::fx::{Fx, TAIL_BEATS};
use super::{ALL, Clip, Control, EffectClip, Mix, Play, SampleClip, SongClip, Sound, value_at};

/// Frames worked at once.
pub const BLOCK: usize = 512;

type Frames = Arc<Vec<[f32; 2]>>;

/// A song's audio (or the stems asked of it summed) at the mix's rate.
fn load(path: &str, stems: u8, rate: u32) -> Result<Frames, String> {
    let read = |p: &std::path::Path| -> Result<Vec<[f32; 2]>, String> {
        let t = sugar_decode::file(p).map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(resample(&t.frames, t.rate, rate))
    };
    let path = std::path::Path::new(path);
    if stems == ALL {
        return read(path).map(Arc::new);
    }
    let Some(djsugar_engine::stems::StemSource::Files(files)) = djsugar_engine::stems::find(path) else {
        return read(path).map(Arc::new);
    };
    let mut sum: Vec<[f32; 2]> = Vec::new();
    // Files are kept in the order drums, bass, other, vocals: the bits' order.
    for (_, f) in files.iter().enumerate().filter(|(k, _)| stems & (1 << k) != 0) {
        let part = read(f)?;
        if sum.len() < part.len() {
            sum.resize(part.len(), [0.0; 2]);
        }
        for (s, p) in sum.iter_mut().zip(&part) {
            s[0] += p[0];
            s[1] += p[1];
        }
    }
    Ok(Arc::new(sum))
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

/// Taps each side of a windowed-sinc resampler.
const TAPS: i64 = 24;

/// `frames` at `from` per second brought to `to`, through a windowed sinc low-passed below the lower Nyquist.
pub fn resample(frames: &[[f32; 2]], from: u32, to: u32) -> Vec<[f32; 2]> {
    if from == to || frames.is_empty() {
        return frames.to_vec();
    }
    let step = f64::from(from) / f64::from(to);
    let cut = (f64::from(to) / f64::from(from)).min(1.0) * 0.97;
    let reach = (TAPS as f64 / cut).ceil() as i64;
    let n = (frames.len() as f64 / step).floor() as usize;
    let kernel = |x: f64, c: i64| -> Vec<f64> {
        let w: Vec<f64> = (c - reach + 1..=c + reach)
            .map(|k| {
                let d = x - k as f64;
                let w = d / reach as f64;
                let window = 0.42 + 0.5 * (PI * w).cos() + 0.08 * (2.0 * PI * w).cos();
                let a = d * cut * PI;
                if a.abs() < 1e-12 { window } else { a.sin() / a * window }
            })
            .collect();
        let norm: f64 = w.iter().sum();
        let norm = if norm.abs() > 1e-9 { norm } else { 1.0 };
        w.into_iter().map(|s| s / norm).collect()
    };
    // The rates are whole numbers, so the kernel's offsets repeat every `to / gcd` frames: one kernel per phase,
    // made once, instead of a sine and three cosines per tap per frame.
    let g = gcd(from, to);
    let phases = (to / g) as usize;
    let table: Vec<Vec<f64>> = if phases <= 4096 {
        (0..phases).map(|p| kernel((p as u64 * u64::from(g)) as f64 / f64::from(to), 0)).collect()
    } else {
        Vec::new()
    };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let pos = i as u64 * u64::from(from);
        let c = (pos / u64::from(to)) as i64;
        let made;
        let w = if table.is_empty() {
            made = kernel(pos as f64 / f64::from(to), c);
            &made
        } else {
            &table[((pos % u64::from(to)) / u64::from(g)) as usize]
        };
        let mut acc = [0f64; 2];
        let first = c - reach + 1;
        if first >= 0 && (c + reach) < frames.len() as i64 {
            for (f, s) in frames[first as usize..=(c + reach) as usize].iter().zip(w) {
                acc[0] += f64::from(f[0]) * s;
                acc[1] += f64::from(f[1]) * s;
            }
        } else {
            for (k, s) in (first..=c + reach).zip(w) {
                if let Some(f) = usize::try_from(k).ok().and_then(|k| frames.get(k)) {
                    acc[0] += f64::from(f[0]) * s;
                    acc[1] += f64::from(f[1]) * s;
                }
            }
        }
        out.push([acc[0] as f32, acc[1] as f32]);
    }
    out
}

/// A song clip on its way through the mix.
struct Voice {
    clip: SongClip,
    lane: usize,
    start: i64,
    end: i64,
    /// Mix bars it lasts.
    bars: f64,
    /// Source frames of one pass through the span.
    from: usize,
    len: usize,
    /// Source frames a mix bar takes, when matched.
    per_bar: f64,
    song_bpm: f64,
    audio: Option<Frames>,
    stretch: Option<Stretch>,
    /// Material frames fed to the stretch so far.
    fed: usize,
    isolator: Option<Isolator>,
    filter: Option<SweepFilter>,
    scratch: Vec<f32>,
    out: Vec<f32>,
    /// Where its actions take the record, from material frame on; empty when it has none.
    path: Vec<Leg>,
    /// Each stem on its own, when a stem's level moves.
    parts: Option<Vec<Frames>>,
    /// Source frames to a beat.
    beat: f64,
    /// The pitch the stretch was last set to.
    pitch: f32,
}

/// How the record goes from a material frame on.
#[derive(Clone, Copy, Debug)]
enum Way {
    On,
    /// Round a loop this many frames long.
    Round(f64),
    Scratch,
    Brake,
    Backspin,
    Silent,
}

/// A stretch of the record's path: from material frame `k`, at pass frame `pos`, for `len` frames.
#[derive(Clone, Copy, Debug)]
struct Leg {
    k: f64,
    pos: f64,
    len: f64,
    way: Way,
}

impl Leg {
    fn at(&self, d: f64, beat: f64) -> Option<f64> {
        let d = d.min(self.len);
        Some(match self.way {
            Way::On => self.pos + d,
            Way::Round(l) => self.pos + d.rem_euclid(l.max(1.0)),
            Way::Scratch => {
                self.pos + d - 1.5 * beat / std::f64::consts::TAU * (std::f64::consts::TAU * d / beat).sin()
            }
            Way::Brake => self.pos + d - d * d / (2.0 * self.len.max(1.0)),
            Way::Backspin => self.pos - 3.0 * (d - d * d / (2.0 * self.len.max(1.0))),
            Way::Silent => return None,
        })
    }
}

/// The path a clip's actions lay, in material frames: `per_bar` of them to a clip bar, `beat` to a beat, the
/// file's frame `from` the pass's start.
fn path(c: &SongClip, per_bar: f64, beat: f64, from: usize, rate: f64) -> Vec<Leg> {
    if c.actions.is_empty() {
        return Vec::new();
    }
    let mut legs = vec![Leg { k: 0.0, pos: 0.0, len: f64::INFINITY, way: Way::On }];
    for a in &c.actions {
        let k = a.bar * per_bar;
        let Some(i) = legs.iter().rposition(|l| l.k <= k) else { continue };
        let last = legs[i];
        legs.truncate(i + 1);
        let here = last.at(k - last.k, beat).unwrap_or(last.pos);
        legs[i].len = k - last.k;
        let held = |bars: f64| bars * per_bar;
        let mut push = |pos: f64, len: f64, way: Way| {
            let k = legs.last().map_or(0.0, |l| l.k + l.len);
            legs.push(Leg { k, pos, len, way });
        };
        match a.play {
            Play::Jump { to, .. } => push(to * rate - from as f64, f64::INFINITY, Way::On),
            Play::Loop { beats, bars } | Play::Roll { beats, bars } => {
                let l = f64::from(beats) * beat;
                push(here, held(bars), Way::Round(l));
                let after = if matches!(a.play, Play::Loop { .. }) {
                    here + held(bars).rem_euclid(l.max(1.0))
                } else {
                    here + held(bars)
                };
                push(after, f64::INFINITY, Way::On);
            }
            Play::Scratch { bars } => {
                push(here, held(bars), Way::Scratch);
                push(here + held(bars), f64::INFINITY, Way::On);
            }
            Play::Brake { bars } => {
                push(here, held(bars), Way::Brake);
                push(here, f64::INFINITY, Way::Silent);
            }
            Play::Backspin { bars } => {
                push(here, held(bars), Way::Backspin);
                push(here, f64::INFINITY, Way::Silent);
            }
        }
    }
    legs
}

impl Voice {
    /// The material at frame `k` as its actions take the record, blended between source frames.
    fn sample(&self, audio: &[[f32; 2]], k: i64, stems: [f32; 4]) -> [f32; 2] {
        if self.path.is_empty() {
            return self.mixed(audio, k, stems);
        }
        let kf = k as f64;
        let i = self.path.partition_point(|l| l.k <= kf).saturating_sub(1);
        let leg = self.path[i];
        let Some(pos) = leg.at(kf - leg.k, self.beat) else { return [0.0; 2] };
        let base = pos.floor();
        let f = (pos - base) as f32;
        let (a, b) = (self.mixed(audio, base as i64, stems), self.mixed(audio, base as i64 + 1, stems));
        [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
    }

    /// Material frame `k`, from its stems at their levels when they are kept apart; past the span (a jump took it
    /// there) straight from the file.
    fn mixed(&self, audio: &[[f32; 2]], k: i64, stems: [f32; 4]) -> [f32; 2] {
        let inside = k >= 0 && k < (self.len * self.clip.loops.max(1) as usize) as i64;
        let at = |a: &[[f32; 2]]| {
            if inside {
                return self.material(a, k);
            }
            usize::try_from(self.from as i64 + k).ok().and_then(|i| a.get(i)).copied().unwrap_or([0.0; 2])
        };
        let Some(parts) = &self.parts else { return at(audio) };
        let mut out = [0.0; 2];
        for (part, g) in parts.iter().zip(stems) {
            let x = at(part);
            out[0] += x[0] * g;
            out[1] += x[1] * g;
        }
        out
    }

    fn material(&self, audio: &[[f32; 2]], k: i64) -> [f32; 2] {
        let total = (self.len * self.clip.loops.max(1) as usize) as i64;
        if k < 0 || k >= total || self.len == 0 {
            return [0.0; 2];
        }
        let k = (k as usize) % self.len;
        let k = if self.clip.reverse { self.len - 1 - k } else { k };
        audio.get(self.from + k).copied().unwrap_or([0.0; 2])
    }
}

struct Hit {
    lane: usize,
    frame: i64,
    sound: Frames,
    step: f64,
    gain: f32,
}

impl std::fmt::Debug for Renderer<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renderer").field("frame", &self.frame).field("end", &self.end).finish_non_exhaustive()
    }
}

/// The longest render or export, in seconds: four hours. Past it a mix is surely a mistake (a tempo line or a span
/// gone wrong), and an export says so in words instead of filling the disk.
pub const MAX_SECONDS: f64 = 4.0 * 3600.0;

/// What a render plays: a mix, from a bar, with some lanes or all.
pub struct Renderer<'a> {
    mix: Mix,
    songs: &'a dyn Songs,
    voices: Vec<Voice>,
    hits: Vec<Hit>,
    fx: Vec<(Option<usize>, i64, i64, Fx)>,
    frame: i64,
    pub end: i64,
    cache: HashMap<(String, u8), Frames>,
    lanes: Vec<Vec<[f32; 2]>>,
    /// Problems met while playing (a file that would not open), each said once.
    pub problems: Vec<String>,
}

fn db(x: f32) -> f32 {
    10f32.powf(x / 20.0)
}

impl<'a> Renderer<'a> {
    /// Ready to play `mix` from `bar`; only `solo` lanes when given (an export lane by lane).
    pub fn new(mix: &Mix, songs: &'a dyn Songs, bar: f64, solo: Option<usize>) -> Self {
        let mix = mix.clone();
        let rate = f64::from(mix.rate);
        let mut voices = Vec::new();
        let mut fx = Vec::new();
        let mut hits = Vec::new();
        let mut kits = None;
        let mut sounds: HashMap<String, Frames> = HashMap::new();
        let mut problems = Vec::new();
        for (li, lane) in mix.lanes.iter().enumerate() {
            if lane.mute || solo.is_some_and(|s| s != li) {
                continue;
            }
            for c in &lane.clips {
                match c {
                    Clip::Song(c) => {
                        let map = songs.map(&c.path);
                        let bars = clip_bars(&mix, c, map.as_deref());
                        let (a, b) = source_seconds(c, map.as_deref());
                        let from = (a.max(0.0) * rate).round() as usize;
                        let len = ((b * rate).round() as usize).saturating_sub(from);
                        let span_bars = match c.span {
                            super::Span::Bars(x, y) => f64::from(y.saturating_sub(x)).max(1e-9),
                            super::Span::Seconds(..) => (bars / f64::from(c.loops.max(1))).max(1e-9),
                        };
                        let bpm = map.as_ref().map_or(0.0, |m| f64::from(m.bpm));
                        let bpm = if bpm > 0.0 { bpm } else { mix.bpm_at(c.at) };
                        let beat = if c.matched { len as f64 / span_bars / 4.0 } else { rate * 60.0 / bpm };
                        voices.push(Voice {
                            clip: c.clone(),
                            lane: li,
                            start: mix.frame(c.at),
                            end: mix.frame(c.at + bars),
                            bars,
                            from,
                            len,
                            per_bar: len as f64 / span_bars,
                            song_bpm: map.as_ref().map_or(0.0, |m| f64::from(m.bpm)),
                            audio: None,
                            stretch: None,
                            fed: 0,
                            isolator: (c.eq.iter().any(|l| !l.is_empty())
                                || c.autos.iter().any(|a| matches!(a.control, Control::Kill(_))))
                            .then(|| Isolator::new(rate)),
                            filter: (!c.filter.is_empty()).then(|| SweepFilter::new(rate)),
                            scratch: Vec::new(),
                            out: Vec::new(),
                            path: path(c, len as f64 / span_bars, beat, from, rate),
                            parts: None,
                            beat,
                            pitch: f32::from(c.shift),
                        });
                    }
                    Clip::Effect(e) => fx.push(effect(&mix, Some(li), e)),
                    Clip::Sample(s) => {
                        let key = format!("{:?}", s.sound);
                        let sound = match sounds.get(&key) {
                            Some(f) => Some(f.clone()),
                            None => match sample(&s.sound, mix.rate, &mut kits) {
                                Ok(f) => {
                                    sounds.insert(key, f.clone());
                                    Some(f)
                                }
                                Err(e) => {
                                    problems.push(e);
                                    None
                                }
                            },
                        };
                        if let Some(sound) = sound {
                            hits.extend(sample_hits(&mix, li, s, &sound));
                        }
                    }
                }
            }
        }
        if solo.is_none() {
            fx.extend(mix.master.iter().map(|e| effect(&mix, None, e)));
        }
        let end = voices
            .iter()
            .map(|v| v.end)
            .chain(fx.iter().map(|f| f.2))
            .chain(hits.iter().map(|h| h.frame + (h.sound.len() as f64 / h.step) as i64))
            .max()
            .unwrap_or(0);
        let lanes = vec![Vec::new(); mix.lanes.len() + 1];
        let mut r = Renderer {
            frame: mix.frame(bar),
            mix,
            songs,
            voices,
            hits,
            fx,
            end,
            cache: HashMap::new(),
            lanes,
            problems,
        };
        r.fx.sort_by_key(|f| f.1);
        r
    }

    /// How many decoded songs the render holds now.
    pub fn songs_held(&self) -> usize {
        self.cache.len()
    }

    pub fn mix(&self) -> &Mix {
        &self.mix
    }

    /// The frame the next block starts at.
    pub fn frame(&self) -> i64 {
        self.frame
    }

    /// The next `out.len()` frames; false once past the end of everything.
    pub fn next(&mut self, out: &mut [[f32; 2]]) -> bool {
        out.fill([0.0; 2]);
        if self.frame >= self.end {
            // Past the end the frame still moves on, so a caller that loops until a frame always gets there.
            self.frame += out.len() as i64;
            return false;
        }
        let n = out.len() as i64;
        let (f0, f1) = (self.frame, self.frame + n);
        let rate = f64::from(self.mix.rate);
        let (bar0, bar1) = (self.mix.bar_at(f0 as f64 / rate), self.mix.bar_at(f1 as f64 / rate));
        for l in &mut self.lanes {
            l.clear();
            l.resize(out.len(), [0.0; 2]);
        }
        for vi in 0..self.voices.len() {
            if self.voices[vi].end <= f0 || self.voices[vi].start >= f1 {
                continue;
            }
            self.play_voice(vi, f0, out.len(), bar0, bar1);
        }
        self.voices.retain(|v| v.end > f1);
        // A song no clip still to come plays is let go: a long set holds the songs playing now, not all it met.
        let voices = &self.voices;
        self.cache.retain(|(path, _), _| voices.iter().any(|v| v.clip.path == *path));
        for h in &self.hits {
            let lane = &mut self.lanes[h.lane];
            for (i, o) in lane.iter_mut().enumerate() {
                let pos = (f0 + i as i64 - h.frame) as f64 * h.step;
                if pos < 0.0 || pos >= (h.sound.len() - 1) as f64 {
                    continue;
                }
                let (k, f) = (pos as usize, (pos - pos.floor()) as f32);
                let (a, b) = (h.sound[k], h.sound[k + 1]);
                o[0] += (a[0] + (b[0] - a[0]) * f) * h.gain;
                o[1] += (a[1] + (b[1] - a[1]) * f) * h.gain;
            }
        }
        let bpm = self.mix.bpm_at(bar0);
        for (lane, start, end, fx) in &mut self.fx {
            if *start >= f1 || *end <= f0 || lane.is_none() {
                continue;
            }
            Self::run_fx(&mut self.lanes[lane.unwrap_or(0)], fx, &self.mix, f0, bar0, bar1, bpm);
        }
        let master = self.mix.lanes.len();
        let x = |bar: f64| value_at(&self.mix.crossfader, bar, 0.0);
        let (x0, x1) = (x(bar0), x(bar1));
        for (li, l) in self.lanes[..master].iter().enumerate() {
            let g = db(self.mix.lanes[li].gain_db);
            let side = self.mix.side(li);
            let (g0, g1) = (g * side.gain(x0), g * side.gain(x1));
            for (i, (o, x)) in out.iter_mut().zip(l).enumerate() {
                let g = g0 + (g1 - g0) * i as f32 / n as f32;
                o[0] += x[0] * g;
                o[1] += x[1] * g;
            }
        }
        for (lane, start, end, fx) in &mut self.fx {
            if *start >= f1 || *end <= f0 || lane.is_some() {
                continue;
            }
            Self::run_fx(out, fx, &self.mix, f0, bar0, bar1, bpm);
        }
        self.hits.retain(|h| h.frame + (h.sound.len() as f64 / h.step) as i64 > f1);
        self.frame = f1;
        true
    }

    fn run_fx(buf: &mut [[f32; 2]], fx: &mut Fx, mix: &Mix, f0: i64, bar0: f64, bar1: f64, bpm: f64) {
        let start = mix.frame(fx.clip().at);
        let skip = (start - f0).clamp(0, buf.len() as i64) as usize;
        let into = (bar0 - fx.clip().at).max(0.0);
        let bars = (bar1 - bar0) * (buf.len() - skip) as f64 / buf.len().max(1) as f64;
        fx.process(&mut buf[skip..], into, bars, bpm);
    }

    fn play_voice(&mut self, vi: usize, f0: i64, n: usize, bar0: f64, bar1: f64) {
        let rate = self.mix.rate;
        if self.voices[vi].audio.is_none() {
            let (path, stems) = (self.voices[vi].clip.path.clone(), self.voices[vi].clip.stems);
            let stems = if stems != ALL && !self.songs.has_stems(&path) { ALL } else { stems };
            let key = (path.clone(), stems);
            let audio = match self.cache.get(&key) {
                Some(a) => a.clone(),
                None => match load(&path, stems, rate) {
                    Ok(a) => {
                        self.cache.insert(key, a.clone());
                        a
                    }
                    Err(e) => {
                        if !self.problems.contains(&e) {
                            self.problems.push(e);
                        }
                        Arc::new(Vec::new())
                    }
                },
            };
            self.voices[vi].audio = Some(audio);
            let moved = self.voices[vi].clip.autos.iter().any(|a| matches!(a.control, Control::Stem(_)));
            if moved && self.songs.has_stems(&path) {
                let parts: Result<Vec<Frames>, String> = (0..4)
                    .map(|k| {
                        let key = (path.clone(), 16 + k);
                        if let Some(a) = self.cache.get(&key) {
                            return Ok(a.clone());
                        }
                        let a = load(&path, 1 << k, rate)?;
                        self.cache.insert(key, a.clone());
                        Ok(a)
                    })
                    .collect();
                match parts {
                    Ok(p) => self.voices[vi].parts = Some(p),
                    Err(e) if !self.problems.contains(&e) => self.problems.push(e),
                    Err(_) => {}
                }
            }
        }
        let mix_bpm = self.mix.bpm_at(bar0);
        let v = &mut self.voices[vi];
        let audio = v.audio.clone().unwrap_or_default();
        let c = &v.clip;
        let direct = !c.matched || v.song_bpm <= 0.0 || ((mix_bpm / v.song_bpm) - 1.0).abs() < 1e-6;
        let bar_of = |i: usize| bar0 + (bar1 - bar0) * i as f64 / n as f64;
        let pitched = c.autos.iter().any(|a| a.control == Control::Pitch && !a.points.is_empty());
        let still = c.shift == 0 && !pitched;
        // A stem's level at material frame `k`, by the clip bar that frame plays at.
        let per_bar = v.per_bar.max(1e-9);
        let stems = |k: i64| -> [f32; 4] {
            if v.parts.is_none() {
                return [1.0; 4];
            }
            let bar = k as f64 / per_bar;
            [0, 1, 2, 3].map(|s| c.auto(Control::Stem(s), bar).clamp(0.0, 2.0))
        };
        let mut buf = vec![[0f32; 2]; n];
        if direct && still {
            for (i, b) in buf.iter_mut().enumerate() {
                let k = f0 + i as i64 - v.start;
                *b = v.sample(&audio, k, stems(k));
            }
        } else if !c.key_lock && still {
            // Varispeed: the record sped up, pitch and all.
            for (i, b) in buf.iter_mut().enumerate() {
                let p = (bar_of(i) - c.at) * v.per_bar;
                let k = p.floor();
                let f = (p - k) as f32;
                let (a, z) =
                    (v.sample(&audio, k as i64, stems(k as i64)), v.sample(&audio, k as i64 + 1, stems(k as i64)));
                *b = [a[0] + (z[0] - a[0]) * f, a[1] + (z[1] - a[1]) * f];
            }
        } else {
            let skip = (v.start - f0).clamp(0, n as i64) as usize;
            let pitch = f32::from(c.shift) + c.auto(Control::Pitch, bar0 - c.at);
            let mut s = v.stretch.take().unwrap_or_else(|| {
                let mut s = Stretch::preset_default(2, rate);
                s.set_transpose_factor_semitones(pitch, None);
                s.seek(&[0.0; 2 * BLOCK], 1.0);
                s
            });
            if pitch != v.pitch {
                s.set_transpose_factor_semitones(pitch, None);
                v.pitch = pitch;
            }
            let want = if direct {
                (f0 + n as i64 - v.start).max(0) as usize
            } else {
                ((bar1 - c.at).max(0.0) * v.per_bar).round() as usize
            };
            let take = want.saturating_sub(v.fed).max(1);
            let (mut scratch, mut out) = (std::mem::take(&mut v.scratch), std::mem::take(&mut v.out));
            scratch.clear();
            for k in 0..take {
                let k = (v.fed + k) as i64;
                scratch.extend_from_slice(&v.sample(&audio, k, stems(k)));
            }
            v.fed += take;
            out.clear();
            out.resize(2 * (n - skip), 0.0);
            s.process(&scratch, &mut out);
            for (b, o) in buf[skip..].iter_mut().zip(out.as_chunks::<2>().0) {
                *b = *o;
            }
            (v.scratch, v.out, v.stretch) = (scratch, out, Some(s));
        }
        let gain = db(c.gain_db);
        for (i, b) in buf.iter_mut().enumerate() {
            let f = f0 + i as i64;
            if f < v.start || f >= v.end {
                *b = [0.0; 2];
                continue;
            }
            let clip_bar = bar_of(i) - c.at;
            let mut g = gain * c.auto(Control::Volume, clip_bar).clamp(0.0, 1.0);
            if c.fade_in.bars > 0.0 {
                g *= c.fade_in.gain(clip_bar / c.fade_in.bars);
            }
            if c.fade_out.bars > 0.0 {
                g *= c.fade_out.gain((v.bars - clip_bar) / c.fade_out.bars);
            }
            let mut x = [b[0] * g, b[1] * g];
            if let Some(iso) = &mut v.isolator {
                let gains = [0, 1, 2].map(|k| {
                    let kill = c.auto(Control::Kill(k as u8), clip_bar) > 0.5;
                    if kill { 0.0 } else { db(value_at(&c.eq[k], clip_bar, 0.0)) }
                });
                x = iso.process(x, gains);
            }
            if let Some(fl) = &mut v.filter {
                fl.set(f64::from(value_at(&c.filter, clip_bar, 0.0).clamp(-1.0, 1.0)) * 0.5 + 0.5);
                x = fl.process(x);
            }
            *b = x;
        }
        let lane = &mut self.lanes[v.lane];
        for (o, b) in lane.iter_mut().zip(&buf) {
            o[0] += b[0];
            o[1] += b[1];
        }
    }
}

fn effect(mix: &Mix, lane: Option<usize>, e: &EffectClip) -> (Option<usize>, i64, i64, Fx) {
    let rings = matches!(e.effect, super::Effect::Echo | super::Effect::EchoOut | super::Effect::Unit(_));
    let tail = if rings { TAIL_BEATS / 4.0 } else { 0.0 };
    (lane, mix.frame(e.at), mix.frame(e.at + e.bars + tail), Fx::new(e.clone(), mix.rate, mix.seed))
}

fn sample(sound: &Sound, rate: u32, kits: &mut Option<Arc<[djsugar_engine::kits::Kit]>>) -> Result<Frames, String> {
    match sound {
        Sound::File(p) => {
            let t = sugar_decode::file(std::path::Path::new(p)).map_err(|e| format!("{p}: {e}"))?;
            Ok(Arc::new(resample(&t.frames, t.rate, rate)))
        }
        Sound::Kit(k, n) => {
            let kits = kits.get_or_insert_with(|| djsugar_engine::kits::shared(f64::from(rate)));
            let s = kits.get(*k).and_then(|k| k.sounds.get(*n)).ok_or_else(|| format!("no kit sound {k}:{n}"))?;
            let a = s.sample.to_audio();
            let frames: Vec<[f32; 2]> = (0..a.len()).map(|i| a.frame(i)).collect();
            Ok(Arc::new(resample(&frames, a.sample_rate, rate)))
        }
    }
}

fn sample_hits(mix: &Mix, lane: usize, s: &SampleClip, sound: &Frames) -> Vec<Hit> {
    let times = if s.every > 0.0 { s.times.max(1) } else { 1 };
    (0..times)
        .map(|k| Hit {
            lane,
            frame: mix.frame(s.at + f64::from(k) * f64::from(s.every) / 4.0),
            sound: sound.clone(),
            step: 2f64.powf(f64::from(s.pitch) / 12.0),
            gain: db(s.gain_db),
        })
        .collect()
}
