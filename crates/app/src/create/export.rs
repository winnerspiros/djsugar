//! Create written out: the song, its loop, a pattern or the clips launched, mixed or as stems, in several formats
//! from one render. Stems are made side by side over the cores. A file is written under a hidden name and shown
//! once whole.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use djsugar_engine::audio_out::{AudioFormat as Format, ExportWriter, KINDS};
use djsugar_engine::dsp::Limiter;
use djsugar_engine::loudness::LoudnessMeter;
use djsugar_studio as studio;
use serde_json::{Value, json};

use super::pads::Pad;
use super::render::{self, Decoded, TICK, What};
use super::{Channel, Clip, Ear, Kind, NAMES, NOWHERE, PPQ, Project, SCALES, STEP, Sound};
pub use crate::prepare::mix::export::{CLUB_LUFS, Job, SHARE_LUFS};
use crate::prepare::mix::export::{Dither, Exists, file_name, place};

/// What of the project is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Song,
    /// The song's loop region.
    Loop,
    /// The open pattern.
    Pattern,
    Launched,
}

impl Range {
    pub const ALL: [(Range, &'static str); 4] =
        [(Range::Song, "Song"), (Range::Loop, "Loop"), (Range::Pattern, "Pattern"), (Range::Launched, "Launched")];
}

/// One file of the whole mix, or one for each part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parts {
    Mix,
    /// Each channel, and each track of audio clips, through its strip and sends.
    Channels,
    /// Each mixer strip with what plays into it.
    Strips,
    /// Each pattern of the project, whatever the range.
    Patterns,
}

impl Parts {
    pub const ALL: [(Parts, &'static str); 4] = [
        (Parts::Mix, "One mix"),
        (Parts::Channels, "Each channel"),
        (Parts::Strips, "Each strip"),
        (Parts::Patterns, "Each pattern"),
    ];
}

/// What happens to the sound still ringing at the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tail {
    /// Let ring until it is silent.
    Ring,
    /// Cut on the bar.
    Cut,
    /// Laid over the start, so the file loops as it plays round.
    Wrap,
}

impl Tail {
    pub const ALL: [(Tail, &'static str); 3] = [(Tail::Ring, "Rings out"), (Tail::Cut, "Cut"), (Tail::Wrap, "Loops")];
}

/// How loud a mix is made; stems keep their level so they still add up to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    AsMixed,
    /// The highest peak brought to -1 dB.
    Peak,
    /// About -14 LUFS, as streaming plays, and -9, for a club.
    Share,
    Club,
}

impl Level {
    pub const ALL: [(Level, &'static str); 4] = [
        (Level::AsMixed, "As mixed"),
        (Level::Peak, "Peak -1 dB"),
        (Level::Share, "-14 LUFS"),
        (Level::Club, "-9 LUFS"),
    ];
}

pub const RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];
pub const REPEATS: [u8; 4] = [1, 2, 4, 8];
/// The longest a tail is let ring, in seconds, and how quiet it is taken to be silent.
const RING: f32 = 12.0;
const SILENT: f32 = 1e-4;
/// A mix over full scale is held under this; one brought to a level too.
const CEILING_DB: f32 = -1.0;
const AS_MIXED_CEILING_DB: f32 = -0.1;
/// Of the work, the share the render takes; the rest is writing.
const RENDER_SHARE: f32 = 0.8;

/// Everything picked in the export sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub range: Range,
    pub parts: Parts,
    /// By place in [`KINDS`]: whether the kind is written, and its quality.
    pub formats: [(bool, Format); KINDS.len()],
    pub rate: u32,
    pub tail: Tail,
    pub repeats: u8,
    pub level: Level,
    pub mono: bool,
    /// The master's effects on stems too.
    pub master: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            range: Range::Song,
            parts: Parts::Mix,
            formats: std::array::from_fn(|i| (i == 0, KINDS[i])),
            rate: 48_000,
            tail: Tail::Ring,
            repeats: 1,
            level: Level::AsMixed,
            mono: false,
            master: false,
        }
    }
}

impl Options {
    pub fn to_json(&self) -> Value {
        let at = |i: Option<usize>| i.unwrap_or(0);
        json!({
            "range": at(Range::ALL.iter().position(|x| x.0 == self.range)),
            "parts": at(Parts::ALL.iter().position(|x| x.0 == self.parts)),
            "formats": self.formats.map(|(on, f)| json!([on, f.quality()])),
            "rate": self.rate,
            "tail": at(Tail::ALL.iter().position(|x| x.0 == self.tail)),
            "repeats": self.repeats,
            "level": at(Level::ALL.iter().position(|x| x.0 == self.level)),
            "mono": self.mono, "master": self.master,
        })
    }

    pub fn from_json(v: &Value) -> Options {
        let d = Options::default();
        let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
        let on = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        let mut formats = d.formats;
        for (i, f) in formats.iter_mut().enumerate() {
            if let Some(x) = v.get("formats").and_then(|x| x.get(i)) {
                f.0 = x.get(0).and_then(Value::as_bool).unwrap_or(f.0);
                f.1 = x.get(1).and_then(Value::as_u64).map_or(f.1, |q| f.1.with_quality(q as u32));
            }
        }
        Options {
            range: Range::ALL.get(n("range")).map_or(d.range, |x| x.0),
            parts: Parts::ALL.get(n("parts")).map_or(d.parts, |x| x.0),
            formats,
            rate: Some(n("rate") as u32).filter(|r| RATES.contains(r)).unwrap_or(d.rate),
            tail: Tail::ALL.get(n("tail")).map_or(d.tail, |x| x.0),
            repeats: Some(n("repeats") as u8).filter(|r| REPEATS.contains(r)).unwrap_or(1),
            level: Level::ALL.get(n("level")).map_or(d.level, |x| x.0),
            mono: on("mono"),
            master: on("master"),
        }
    }

    fn picked(&self) -> impl Iterator<Item = Format> {
        self.formats.into_iter().filter(|f| f.0).map(|f| f.1)
    }

    /// How long one file lasts without its tail, in seconds, how many files are written, and about how many bytes
    /// they take.
    pub fn size(&self, p: &Project, pattern: usize) -> (f64, usize, u64) {
        let lengths: Vec<f64> = match self.parts {
            Parts::Patterns => (0..p.patterns.len())
                .filter(|&i| sounds(p, i))
                .map(|i| seconds(p, What::Pattern(i), span(p, What::Pattern(i), Range::Pattern)))
                .collect(),
            _ => {
                let what = self.what(pattern);
                let one = seconds(p, what, span(p, what, self.range));
                vec![one; self.pieces(p, what).len()]
            }
        };
        let times = f64::from(self.repeats);
        let bytes = |f: Format| match f {
            Format::Opus(k) | Format::Mp3(k) | Format::Vorbis(k) => f64::from(k) * 125.0,
            Format::Wav(b) => f64::from(f.rate(self.rate)) * f64::from(b) / 4.0,
            // What FLAC takes of music, more or less.
            Format::Flac(b) => f64::from(f.rate(self.rate)) * f64::from(b) / 4.0 * 0.65,
        };
        let a_second: f64 = self.picked().map(bytes).sum();
        let total: f64 = lengths.iter().sum::<f64>() * times;
        (
            lengths.iter().copied().fold(0.0, f64::max) * times,
            lengths.len() * self.picked().count(),
            (total * a_second) as u64,
        )
    }

    pub fn what(&self, pattern: usize) -> What {
        match self.range {
            Range::Song | Range::Loop => What::Song,
            Range::Pattern => What::Pattern(pattern),
            Range::Launched => What::Launched,
        }
    }

    /// The files' parts for `what`: each a name and the project with only that part sounding.
    fn pieces(&self, p: &Project, what: What) -> Vec<Piece> {
        let heard = |c: usize| !p.channels[c].mute && !heard_on(p, c).is_empty() && plays(p, what, c);
        let audio: Vec<usize> = {
            let on = |c: &Clip| matches!(c.kind, Kind::Audio(_)).then_some(c.track);
            let mut t: Vec<usize> = render::clips(p, what).iter().filter_map(on).collect();
            t.sort_unstable();
            t.dedup();
            t
        };
        let channels = (0..p.channels.len()).filter(|&c| heard(c));
        match self.parts {
            Parts::Mix | Parts::Patterns => {
                vec![Piece::default()]
            }
            Parts::Channels => channels
                .map(|c| Piece { name: p.channels[c].name.clone(), channels: vec![c], ..Piece::default() })
                .chain(audio.iter().map(|&t| Piece { name: track_name(p, t), tracks: vec![t], ..Piece::default() }))
                .collect(),
            Parts::Strips => {
                let mut by: Vec<Piece> = p
                    .strips
                    .iter()
                    .enumerate()
                    .map(|(i, s)| Piece { name: s.name.clone(), strip: Some(i), ..Piece::default() })
                    .collect();
                channels.for_each(|c| heard_on(p, c).into_iter().for_each(|s| by[s].channels.push(c)));
                // Each track of audio plays into a strip of its own choosing.
                audio.iter().for_each(|&t| by[p.track(t).strip.min(p.strips.len() - 1)].tracks.push(t));
                by.retain(|x| !x.channels.is_empty() || !x.tracks.is_empty());
                by
            }
        }
    }
}

/// Part of the mix: the channels and the playlist's audio tracks in it. With neither it is the whole mix.
#[derive(Default)]
struct Piece {
    name: String,
    channels: Vec<usize>,
    tracks: Vec<usize>,
    /// The strip it is what goes through, when it is one's.
    strip: Option<usize>,
}

/// The strips channel `c` is heard on: its own and those its other outputs or its pads go to, as far as what is soloed lets them through.
fn heard_on(p: &Project, c: usize) -> Vec<usize> {
    let ch = &p.channels[c];
    let last = p.strips.len() - 1;
    let mut on: Vec<usize> = match &ch.sound {
        Sound::Kit(kit) => {
            let solo = kit.pads.iter().any(|q| q.solo);
            let sounding = kit.pads.iter().filter(|q| !q.layers.is_empty() && !q.mute && (q.solo || !solo));
            sounding.map(|q| q.strip.unwrap_or(ch.strip).min(last)).collect()
        }
        _ => std::iter::once(&ch.strip).chain(&ch.outputs).map(|s| (*s).min(last)).collect(),
    };
    on.sort_unstable();
    on.dedup();
    // The master alone is all there is.
    let soloed = p.channels.iter().any(|x| x.solo) || p.strips.iter().skip(1).any(|x| x.solo);
    on.retain(|&s| !soloed || ch.solo || leads_to_solo(p, s));
    on
}

/// Track `t` by its own name, or its number.
fn track_name(p: &Project, t: usize) -> String {
    Some(p.track(t).name).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("Track {}", t + 1))
}

/// Whether strip `s` is soloed or feeds one that is, by its output or a send, through others or straight.
fn leads_to_solo(p: &Project, s: usize) -> bool {
    reaches(p, s, |i| p.strips[i].solo)
}

/// Whether strip `s`, or one its sound goes on to short of the master, is one `of` those looked for.
fn reaches(p: &Project, s: usize, of: impl Fn(usize) -> bool) -> bool {
    let (mut seen, mut open) = (vec![false; p.strips.len()], vec![s]);
    while let Some(i) = open.pop() {
        if i == 0 || i >= seen.len() || std::mem::replace(&mut seen[i], true) {
            continue;
        }
        if of(i) {
            return true;
        }
        open.push(p.strips[i].output);
        open.extend(p.strips[i].sends.iter().map(|x| x.to));
    }
    false
}

/// The strips that others listen to and `x` plays nothing into, with those that lead there, cut off from the mix: they
/// play on unheard, so what they key in a part alone moves as it does in the whole mix.
fn only_keying(q: &mut Project, x: &Piece) -> Vec<usize> {
    let n = q.strips.len();
    let sounding = x.channels.iter().map(|&c| &q.channels[c]);
    let mut own: Vec<usize> = sounding.flat_map(|c| c.outputs.iter().copied().chain([c.strip])).collect();
    own.extend(x.tracks.iter().map(|&t| q.track(t).strip));
    let mut unheard = Vec::new();
    for k in (1..n).filter(|&k| q.strips.iter().any(|s| s.hears(Ear::Strip(k)))) {
        let mut up = vec![k];
        while let Some(more) = (1..n).find(|i| {
            let s = &q.strips[*i];
            !up.contains(i) && (up.contains(&s.output) || s.sends.iter().any(|x| up.contains(&x.to)))
        }) {
            up.push(more);
        }
        if !up.iter().any(|i| own.contains(i)) {
            unheard.extend(up);
        }
    }
    for &i in &unheard {
        let s = &mut q.strips[i];
        s.sends.retain(|x| unheard.contains(&x.to));
        s.output = if unheard.contains(&s.output) { s.output } else { NOWHERE };
    }
    // A plugin that plays into one of these through one of its outputs and elsewhere through others: those go nowhere.
    let split = |c: &super::Channel| {
        let ways = || c.outputs.iter().chain([&c.strip]);
        ways().any(|to| unheard.contains(to)) && !ways().all(|to| unheard.contains(to))
    };
    if (0..q.channels.len()).any(|c| !x.channels.contains(&c) && split(&q.channels[c])) {
        let away = q.add_strip("");
        q.strips[away].output = NOWHERE;
        let others = q.channels.iter_mut().enumerate().filter(|(c, ch)| !x.channels.contains(c) && split(ch));
        for (_, ch) in others {
            let ways = ch.outputs.iter_mut().chain([&mut ch.strip]);
            ways.filter(|to| !unheard.contains(to)).for_each(|to| *to = away);
        }
        unheard.push(away);
    }
    unheard
}

/// Whether pattern `i` has anything in it.
fn sounds(p: &Project, i: usize) -> bool {
    p.patterns.get(i).is_some_and(|x| x.steps.iter().flatten().any(|v| *v > 0) || x.notes.iter().any(|n| !n.is_empty()))
}

/// Whether channel `c` plays anything in `what`.
fn plays(p: &Project, what: What, c: usize) -> bool {
    let has = |i: usize| {
        p.patterns.get(i).is_some_and(|x| {
            // Its own notes, or those of a channel it is layered under.
            let own = |c: usize| c < p.channels.len() && !x.is_empty(c);
            own(c) || (0..p.channels.len()).any(|k| p.channels[k].layers.contains(&c) && !p.channels[k].mute && own(k))
        })
    };
    match what {
        What::Pattern(i) => has(i),
        _ => render::clips(p, what).iter().any(|k| matches!(k.kind, Kind::Pattern(i) if has(i))),
    }
}

/// The steps of `what` that are written.
fn span(p: &Project, what: What, range: Range) -> (u32, u32) {
    let end = render::clips(p, what).iter().map(|c| c.end_ticks().div_ceil(STEP)).max().unwrap_or(0);
    match range {
        Range::Loop => p.looped.unwrap_or((0, end)),
        _ => (0, end),
    }
}

/// How long `from..to` steps of `what` last, by the tempo lane for the song.
fn seconds(p: &Project, what: What, (from, to): (u32, u32)) -> f64 {
    let mut m = tempo(p, what);
    m.prepare(1.0);
    let at = |s: u32| m.sample_at((i64::from(s * STEP) * TICK) as f64);
    at(to) - at(from)
}

fn tempo(p: &Project, what: What) -> studio::TempoMap {
    match what {
        What::Song => render::tempo_map(p, 0),
        _ => studio::TempoMap::new(f64::from(p.bpm)),
    }
}

/// A render to make: its file's name, the engine's project, and the ticks played.
struct Task {
    name: String,
    built: render::Built,
    ticks: (i64, i64),
    beats: f64,
    bpm: f64,
    /// Kept at its level, being one part of a mix.
    stem: bool,
}

fn tasks(p: &Project, o: &Options, pattern: usize) -> Vec<Task> {
    let mut decoded = Decoded::default();
    // `still` channels are given nothing to play, so a stem costs little more than its own part.
    let mut one = |p: &Project, what: What, range: Range, name: String, clips: &[Clip], still: &[usize]| {
        let (from, to) = span(p, what, range);
        let mut built = render::to_studio(p, clips, 0, &mut decoded);
        built.project.tempo = tempo(p, what);
        let tick = |s: u32| i64::from(s * STEP) * TICK;
        for id in still.iter().filter_map(|&c| built.tracks.get(c).copied().flatten()) {
            if let Some(t) = built.project.track_mut(id) {
                t.clips.clear();
            }
        }
        let stem = !still.is_empty() || o.parts == Parts::Channels || o.parts == Parts::Strips;
        let bpm = f64::from(if what == What::Song { p.bpm_at(from as f32) } else { p.bpm });
        let beats = f64::from(to - from) * f64::from(STEP) / f64::from(PPQ);
        Task { name, built, ticks: (tick(from), tick(to)), beats, bpm, stem }
    };
    if o.parts == Parts::Patterns {
        let all = (0..p.patterns.len()).filter(|&i| sounds(p, i)).collect::<Vec<_>>();
        return all
            .into_iter()
            .map(|i| {
                let what = What::Pattern(i);
                one(p, what, Range::Pattern, p.patterns[i].name.clone(), &render::clips(p, what), &[])
            })
            .collect();
    }
    let what = o.what(pattern);
    let clips = render::clips(p, what);
    let mut pieces = o.pieces(p, what);
    if o.parts == Parts::Mix {
        let name = std::mem::take(&mut pieces[0].name);
        return vec![one(p, what, o.range, name, &clips, &[])];
    }
    pieces
        .into_iter()
        .map(|x| {
            // The part alone, through its strips and sends.
            let mut q = p.clone();
            let keys: Vec<usize> =
                q.strips.iter().flat_map(|s| &s.inserts).filter_map(|i| i.key.and_then(Ear::channel)).collect();
            let unheard = only_keying(&mut q, &x);
            let mut still = Vec::new();
            let nowhere = q.strips.len();
            for (c, ch) in q.channels.iter_mut().enumerate() {
                ch.solo = false;
                // A kit's pads may play into a strip others listen to though its own does not.
                let pads = if let Sound::Kit(kit) = &ch.sound { kit.strips() } else { Vec::new() };
                let keys_one = pads.iter().chain([&ch.strip]).any(|s| unheard.contains(s));
                if x.channels.contains(&c) || keys_one {
                    // Of one with several outputs, what goes another way, or is not heard, plays into a strip that is
                    // silent: a kit's pads there still cut the others off.
                    let on = if x.channels.contains(&c) { heard_on(p, c) } else { Vec::new() };
                    let ours = |s: usize| unheard.contains(&s) || x.strip.map_or(on.contains(&s), |only| only == s);
                    ch.outputs.iter_mut().filter(|o| !ours(**o)).for_each(|o| *o = nowhere);
                    if let Sound::Kit(kit) = &mut ch.sound {
                        let away = |q: &&mut Pad| q.strip.is_some_and(|s| !ours(s));
                        kit.pads.iter_mut().filter(away).for_each(|q| q.strip = Some(nowhere));
                    }
                    // The rest stay the channel's own sound, which is what a compressor hears of it.
                    if !ours(ch.strip) {
                        ch.strip = nowhere;
                    }
                    continue;
                }
                // Turned down where another channel plays its notes or a compressor hears it, else gone.
                if keys.contains(&c) || ch.layers.iter().any(|l| x.channels.contains(l)) {
                    ch.volume = 0.0;
                } else {
                    still.push(c);
                }
            }
            // What a strip heard alone shuts out of the mix is out of the part too, unless a channel heard alone comes
            // through the part's own strip, which opens that.
            let on: Vec<usize> = match x.strip {
                Some(s) => vec![s],
                None => x.channels.iter().flat_map(|&c| heard_on(p, c)).collect(),
            };
            let open = |k: &Channel| {
                let pads = if let Sound::Kit(kit) = &k.sound { kit.strips() } else { Vec::new() };
                let mut to = std::iter::once(k.strip).chain(k.outputs.iter().copied()).chain(pads);
                k.solo && to.any(|s| on.contains(&s) || reaches(p, s, |i| on.contains(&i)))
            };
            if p.channels.iter().any(open) {
                q.strips.iter_mut().for_each(|s| s.solo = false);
            }
            q.add_strip("Unheard");
            q.strips[nowhere].mute = true;
            if !o.master {
                q.strips[0].fx_off = true;
            }
            let ours = |c: &&Clip| {
                let keys = || unheard.contains(&q.track(c.track).strip);
                !matches!(c.kind, Kind::Audio(_)) || x.tracks.contains(&c.track) || keys()
            };
            let clips: Vec<Clip> = clips.iter().filter(ours).cloned().collect();
            one(&q, what, o.range, x.name, &clips, &still)
        })
        .collect()
}

/// `s` with what rings past `len` frames dealt with as `tail` says, repeated `times`, folded to one side if `mono`.
fn finish(s: studio::Sample, len: usize, tail: Tail, times: usize, mono: bool) -> Vec<f32> {
    let n = s.len();
    let len = len.min(n);
    let frame = |i: usize| {
        if mono {
            let m = (s.left[i] + s.right[i]) * 0.5;
            [m, m]
        } else {
            [s.left[i], s.right[i]]
        }
    };
    let ringing = match tail {
        Tail::Cut => len,
        _ => (len..n).rev().find(|&i| s.left[i].abs().max(s.right[i].abs()) > SILENT).map_or(len, |i| i + 1),
    };
    let whole = len * times;
    let frames = if tail == Tail::Ring { whole + ringing - len } else { whole };
    let mut out = vec![0.0f32; frames * 2];
    for k in 0..times {
        for i in 0..ringing {
            let mut at = k * len + i;
            if at >= frames {
                if tail != Tail::Wrap || frames == 0 {
                    break;
                }
                at %= frames;
            }
            let f = frame(i);
            out[at * 2] += f[0];
            out[at * 2 + 1] += f[1];
        }
    }
    // Cut mid sound, a note would click.
    if tail == Tail::Cut && ringing < n {
        let fade = ((s.rate * 0.003) as usize).min(frames);
        for i in 0..fade {
            let g = i as f32 / fade as f32;
            let at = (frames - 1 - i) * 2;
            out[at] *= g;
            out[at + 1] *= g;
        }
    }
    out
}

/// Brings `x` to `level`, held under full scale by a true-peak limiter whenever it would pass it.
fn bring(x: &mut [f32], rate: u32, level: Level) {
    let mut meter = LoudnessMeter::new(f64::from(rate));
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak == 0.0 {
        return;
    }
    let db = |v: f32| 10f32.powf(v / 20.0);
    let to = |want: f32, meter: &mut LoudnessMeter| {
        x.as_chunks::<2>().0.iter().for_each(|f| meter.push(*f));
        meter.finish().map_or(1.0, |l| db((want - l.lufs).clamp(-30.0, 30.0)))
    };
    let (gain, ceiling) = match level {
        Level::AsMixed => (1.0, AS_MIXED_CEILING_DB),
        Level::Peak => (db(CEILING_DB) / peak, CEILING_DB),
        Level::Share => (to(SHARE_LUFS, &mut meter), CEILING_DB),
        Level::Club => (to(CLUB_LUFS, &mut meter), CEILING_DB),
    };
    if gain != 1.0 {
        x.iter_mut().for_each(|v| *v *= gain);
    }
    // Between samples a wave passes its samples by a little: near the ceiling the limiter looks for itself.
    if peak * gain * 1.2 < db(ceiling) || level == Level::AsMixed && peak <= 1.0 {
        return;
    }
    let mut l = Limiter::new(f64::from(rate), db(ceiling));
    let late = l.latency() * 2;
    let n = x.len();
    for i in (0..n + late).step_by(2) {
        let y = l.process(if i < n { [x[i], x[i + 1]] } else { [0.0; 2] });
        if i >= late {
            (x[i - late], x[i - late + 1]) = (y[0], y[1]);
        }
    }
}

/// What a WAV says about its loop, for samplers and other studios.
struct Marks {
    rate: u32,
    frames: u32,
    looped: bool,
    beats: u32,
    metre: (u8, u8),
    bpm: f32,
    root: u8,
    /// Section markers by frame.
    markers: Vec<(u32, String)>,
}

/// Adds the loop, tempo and marker chunks after a WAV's sound.
fn mark_wav(path: &Path, m: &Marks) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut out: Vec<u8> = Vec::new();
    let mut chunk = |id: &[u8; 4], body: &[u8]| {
        out.extend_from_slice(id);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        out.resize(out.len().next_multiple_of(2), 0);
    };
    let words = |w: &[u32]| w.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    if m.looped {
        let last = m.frames.saturating_sub(1);
        let period = (1e9 / f64::from(m.rate)) as u32;
        chunk(b"smpl", &words(&[0, 0, period, 60 + u32::from(m.root), 0, 0, 0, 1, 0, 0, 0, 0, last, 0, 0]));
    }
    // Stretches to the tempo when it loops, and has a root note.
    let mut acid = words(&[if m.looped { 0x06 } else { 0x03 }]);
    acid.extend_from_slice(&(60 + u16::from(m.root)).to_le_bytes());
    acid.extend_from_slice(&0x8000u16.to_le_bytes());
    acid.extend_from_slice(&0f32.to_le_bytes());
    acid.extend_from_slice(&m.beats.to_le_bytes());
    acid.extend_from_slice(&u16::from(m.metre.1).to_le_bytes());
    acid.extend_from_slice(&u16::from(m.metre.0).to_le_bytes());
    acid.extend_from_slice(&m.bpm.to_le_bytes());
    chunk(b"acid", &acid);
    if !m.markers.is_empty() {
        let mut cue = words(&[m.markers.len() as u32]);
        let mut names = b"adtl".to_vec();
        for (i, (at, name)) in m.markers.iter().enumerate() {
            let id = i as u32 + 1;
            cue.extend(words(&[id, *at]));
            cue.extend_from_slice(b"data");
            cue.extend(words(&[0, 0, *at]));
            names.extend_from_slice(b"labl");
            names.extend_from_slice(&(name.len() as u32 + 5).to_le_bytes());
            names.extend_from_slice(&id.to_le_bytes());
            names.extend_from_slice(name.as_bytes());
            names.push(0);
            names.resize(names.len().next_multiple_of(2), 0);
        }
        chunk(b"cue ", &cue);
        chunk(b"LIST", &names);
    }
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    let end = f.seek(SeekFrom::End(0))?;
    f.write_all(&out)?;
    let size = u32::try_from(end + out.len() as u64 - 8).unwrap_or(u32::MAX);
    f.seek(SeekFrom::Start(4))?;
    f.write_all(&size.to_le_bytes())
}

/// The project's key as DJ software writes it: "Am", "F#".
fn key_name(p: &Project) -> String {
    let minor = SCALES.get(p.scale).is_some_and(|s| s.1.contains(&3) && !s.1.contains(&4));
    let major = SCALES.get(p.scale).is_some_and(|s| s.1.contains(&4) && !s.1.contains(&3));
    match (minor, major) {
        (false, false) => String::new(),
        _ => format!("{}{}", NAMES[usize::from(p.root % 12)], if minor { "m" } else { "" }),
    }
}

/// Counts pieces of work done, each a share of the whole, for the bar on the screen.
struct Bar<'a> {
    job: &'a Job,
    total: usize,
    done: std::sync::Mutex<f32>,
}

impl Bar<'_> {
    fn add(&self, share: f32) -> Result<(), String> {
        if let Ok(mut d) = self.done.lock() {
            *d += share / self.total.max(1) as f32;
            self.job.done.store((*d * 1000.0).min(1000.0) as u32, Ordering::Relaxed);
        }
        if self.job.cancel.load(Ordering::Relaxed) { Err("Export stopped".into()) } else { Ok(()) }
    }
}

/// Renders and writes one task in every format; its files. `helpers` are the threads that render beside this one,
/// as many as there is room for when none are named.
fn write_one(
    p: &Project,
    o: &Options,
    t: &Task,
    dir: &Path,
    bar: &Bar,
    helpers: Option<usize>,
) -> Result<Vec<PathBuf>, String> {
    let setup = studio::Setup { helpers, ..render::setup(o.rate as f32) };
    let ring = if o.tail == Tail::Cut { 0.05 } else { RING };
    let mut map = t.built.project.tempo.clone();
    map.prepare(f64::from(o.rate));
    let len = (map.sample_at(t.ticks.1 as f64) - map.sample_at(t.ticks.0 as f64)) as usize;
    let (mut told, target) = (0.0, [studio::Target::Master]);
    let mut step = |share: f32| {
        let go = bar.add((share - told) * RENDER_SHARE).is_ok();
        told = share;
        go
    };
    let made = studio::render::renders(&t.built.project, &t.built.bank, &setup, &target, t.ticks, ring, &mut step);
    let s = made.and_then(|mut m| m.pop()).ok_or("Export stopped")?;
    bar.add((1.0 - told) * RENDER_SHARE)?;
    let mut x = finish(s, len, o.tail, usize::from(o.repeats), o.mono);
    if t.stem && x.iter().all(|v| v.abs() < SILENT) {
        bar.add(1.0 - RENDER_SHARE)?;
        return Ok(Vec::new());
    }
    bring(&mut x, o.rate, if t.stem { Level::AsMixed } else { o.level });
    let formats: Vec<Format> = o.picked().collect();
    let name = match t.name.is_empty() {
        true => p.name.clone(),
        false => format!("{} - {}", p.name, t.name),
    };
    let name = file_name("{name}", &name, "", "");
    let song = o.range == Range::Song || o.range == Range::Loop;
    let marks = Marks {
        rate: o.rate,
        frames: (x.len() / 2) as u32,
        looped: o.tail == Tail::Wrap,
        beats: (t.beats * f64::from(o.repeats)).round() as u32,
        metre: p.sig,
        bpm: t.bpm as f32,
        root: p.root,
        markers: p
            .markers
            .iter()
            .filter(|_| song && !t.stem && o.parts == Parts::Mix)
            .map(|m| (i64::from(m.at * STEP) * TICK, m))
            .filter(|(at, _)| (t.ticks.0..t.ticks.1).contains(at))
            .map(|(at, m)| {
                ((map.sample_at(at as f64) - map.sample_at(t.ticks.0 as f64)).round() as u32, m.name.clone())
            })
            .collect(),
    };
    let tags = djsugar_engine::tags::TagFields {
        title: name.clone(),
        bpm: (t.bpm * 100.0).round() / 100.0,
        key: key_name(p),
        ..Default::default()
    };
    let share = (1.0 - RENDER_SHARE) / formats.len().max(1) as f32;
    let one = |f: Format| -> Result<PathBuf, String> {
        // Its place is taken at once, so two files of one name do not meet there.
        static NAMING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let (path, part) = {
            let _one = NAMING.lock();
            let path = place(dir, &name, f.extension(), Exists::Number).ok_or("No free name is left")?;
            std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let hidden = format!(".{}", path.file_name().unwrap_or_default().to_string_lossy());
            let part = path.with_file_name(hidden);
            (path, part)
        };
        let write = || -> std::io::Result<bool> {
            let mut w = ExportWriter::create(&part, f, o.rate)?;
            let mut dither = Dither::new(f.bits(), x.len() as u64);
            let mut block = Vec::with_capacity(8192);
            for c in x.chunks(8192) {
                if bar.job.cancel.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                block.clear();
                block.extend_from_slice(c);
                dither.apply(&mut block);
                w.write(&block)?;
            }
            w.finish()?;
            Ok(true)
        };
        let done = write().map_err(|e| format!("Could not write {}: {e}", path.display()));
        if done != Ok(true) {
            let _ = (std::fs::remove_file(&part), std::fs::remove_file(&path));
            return Err(done.err().unwrap_or_else(|| "Export stopped".into()));
        }
        if let Err(e) = djsugar_engine::tags::write(&part, &tags) {
            crate::log::note(&format!("Create could not tag {}: {e}", path.display()));
        }
        if let Format::Wav(_) = f
            && let Err(e) = mark_wav(&part, &marks)
        {
            crate::log::note(&format!("Create could not mark {}: {e}", path.display()));
        }
        std::fs::rename(&part, &path).map_err(|e| format!("{}: {e}", path.display()))?;
        bar.add(share)?;
        Ok(path)
    };
    // Each format on its own thread: the encoders are the slow part of a short song.
    std::thread::scope(|sc| {
        let rest: Vec<_> = formats.iter().skip(1).map(|&f| sc.spawn(move || one(f))).collect();
        let first = formats.first().map(|&f| one(f));
        let rest = rest.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("The export broke off".into())));
        first.into_iter().chain(rest).collect()
    })
}

/// Writes the project out as `o` says into `dir`, a folder of its own for parts; the files made.
pub fn export(p: &Project, o: &Options, pattern: usize, dir: &Path, job: &Job) -> Result<Vec<PathBuf>, String> {
    if o.picked().next().is_none() {
        return Err("Pick a format first".into());
    }
    let tasks = tasks(p, o, pattern);
    let dir = match o.parts {
        Parts::Mix => dir.to_owned(),
        _ => {
            let word = if o.parts == Parts::Patterns { "patterns" } else { "stems" };
            let base = file_name("{name}", &format!("{} {word}", p.name), "", "");
            let free = |n: u32| dir.join(if n == 1 { base.clone() } else { format!("{base} ({n})") });
            (1..).map(free).find(|d| !d.exists()).unwrap_or_else(|| dir.to_owned())
        }
    };
    if tasks.iter().all(|t| t.ticks.1 <= t.ticks.0) {
        return Err("Nothing plays there to write out".into());
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let bar = Bar { job, total: tasks.len(), done: std::sync::Mutex::new(0.0) };
    // Every render holds its sound in memory, so a phone makes fewer at once.
    let most = if cfg!(any(target_os = "android", target_os = "ios")) { 2 } else { 8 };
    let cores = std::thread::available_parallelism().map_or(2, usize::from);
    let workers = djsugar_engine::background::threads(cores.min(most)).min(tasks.len());
    // Few renders on many cores: each has its share of them.
    let helpers = (workers > 1).then(|| (djsugar_engine::background::threads(cores) / workers).saturating_sub(1));
    let next = AtomicUsize::new(0);
    let work = || {
        // The decks and the screen come first.
        djsugar_engine::background::lower_priority();
        let mut made = Vec::new();
        while let Some((k, t)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|k| Some((k, tasks.get(k)?))) {
            made.push((k, write_one(p, o, t, &dir, &bar, helpers)?));
        }
        Ok::<_, String>(made)
    };
    let made: Result<Vec<_>, String> = std::thread::scope(|sc| {
        let rest: Vec<_> = (1..workers).map(|_| sc.spawn(work)).collect();
        let first = work();
        let rest = rest.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("The export broke off".into())));
        std::iter::once(first).chain(rest).collect()
    });
    let files = made.map(|m| {
        let mut m: Vec<_> = m.into_iter().flatten().collect();
        m.sort_by_key(|x| x.0);
        m.into_iter().flat_map(|x| x.1).collect::<Vec<_>>()
    });
    if o.parts != Parts::Mix && files.as_ref().map_or(true, Vec::is_empty) {
        let _ = std::fs::remove_dir(&dir);
    }
    match files {
        Ok(f) if f.is_empty() => Err("Nothing sounds to write out".into()),
        f => f,
    }
}

/// Starts [`export`] on a thread of its own.
pub fn start(p: Project, o: Options, pattern: usize, dir: PathBuf) -> Arc<Job> {
    let job = Arc::new(Job::default());
    let j = job.clone();
    let spawned = std::thread::Builder::new().name("create-export".into()).spawn(move || {
        let at = std::time::Instant::now();
        let r = export(&p, &o, pattern, &dir, &j);
        match &r {
            Ok(f) => {
                crate::log::note(&format!("Create exported {} files in {:.1} s", f.len(), at.elapsed().as_secs_f32()))
            }
            Err(e) => crate::log::note(&format!("Create export: {e}")),
        }
        j.finish(r);
    });
    if let Err(e) = spawned {
        job.finish(Err(e.to_string()));
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of a test's own, gone when the test ends, passed or failed.
    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl std::ops::Deref for Dir {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    fn dir(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("create-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn only(f: &[usize]) -> [(bool, Format); KINDS.len()] {
        std::array::from_fn(|i| (f.contains(&i), KINDS[i]))
    }

    #[test]
    fn one_render_is_written_in_every_format_picked_tagged_with_its_tempo() {
        let d = dir("formats");
        let o = Options { formats: only(&[0, 1, 2, 3, 4]), ..Options::default() };
        let job = Job::default();
        let files = export(&Project::default(), &o, 0, &d, &job).unwrap();
        assert_eq!(files.len(), KINDS.len());
        assert!(job.progress() > 0.99, "{}", job.progress());
        for f in &files {
            let t = sugar_decode::file(f).unwrap();
            assert!(t.frames.iter().any(|x| x[0].abs() > 0.01), "{} sounds", f.display());
            assert_eq!(djsugar_engine::tags::read(f).unwrap().bpm, 124.0, "{}", f.display());
        }
        let size = |ext: &str| {
            let f = files.iter().find(|f| f.extension().is_some_and(|x| x == ext)).unwrap();
            std::fs::metadata(f).unwrap().len()
        };
        assert!(size("flac") < size("wav"), "{} bytes of FLAC for {} of WAV", size("flac"), size("wav"));
        let again = export(&Project::default(), &o, 0, &d, &Job::default()).unwrap();
        assert!(again.iter().all(|f| !files.contains(f)), "a file there already is left alone");
        assert_eq!(std::fs::read_dir(&*d).unwrap().count(), 2 * KINDS.len(), "and nothing half made is left");
    }

    #[test]
    fn a_loop_lasts_its_bars_exactly_and_says_so() {
        let d = dir("loop");
        let mut p = Project { looped: Some((16, 48)), ..Project::default() };
        p.clips[0].len = 64;
        p.toggle_marker(32);
        let o = Options { range: Range::Loop, tail: Tail::Wrap, repeats: 2, formats: only(&[3]), ..Options::default() };
        let f = export(&p, &o, 0, &d, &Job::default()).unwrap().remove(0);
        let t = sugar_decode::file(&f).unwrap();
        let want = 64.0 * p.seconds_per_step() * 48_000.0;
        assert!((t.frames.len() as f64 - want).abs() < 4.0, "{} frames against {want}", t.frames.len());
        let b = std::fs::read(&f).unwrap();
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize, b.len() - 8);
        let at = |id: &[u8]| b.windows(4).rposition(|w| w == id).unwrap() + 8;
        let word = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        assert_eq!(word(at(b"smpl") + 48) as usize, t.frames.len() - 1, "loops to its last frame");
        assert_eq!(word(at(b"acid") + 12), 16, "sixteen beats");
        assert_eq!(f32::from_bits(word(at(b"acid") + 20)), 124.0);
        assert_eq!(word(at(b"cue ")), 1);
    }

    #[test]
    fn a_tail_is_laid_over_the_start_cut_or_let_ring() {
        let s = || studio::Sample::mono(1000.0, [vec![1.0; 100], vec![0.5; 50], vec![0.0; 50]].concat());
        let left = |t, n| finish(s(), 100, t, n, false).iter().step_by(2).copied().collect::<Vec<f32>>();
        let wrapped = left(Tail::Wrap, 1);
        assert_eq!((wrapped.len(), wrapped[0], wrapped[49], wrapped[50]), (100, 1.5, 1.5, 1.0));
        let rung = left(Tail::Ring, 2);
        assert_eq!((rung.len(), rung[0], rung[100], rung[249]), (250, 1.0, 1.5, 0.5), "the silence after is left out");
        let cut = left(Tail::Cut, 1);
        assert_eq!((cut.len(), cut[0], cut[99]), (100, 1.0, 0.0));
    }

    #[test]
    fn stems_add_up_to_the_mix() {
        let d = dir("stems");
        let mut p = Project::default();
        p.patterns[0].notes[4] = vec![super::super::Note::new(0, 96, 36, 100)];
        // A kit on the drums' strip with its snare on another: each strip's file has the pads that go through it.
        let mut kit = super::super::kits::ready(1).unwrap();
        kit.pads[2].strip = Some(3);
        // The closed hat on the snare's strip still cuts the open one on the drums'.
        kit.pads[6].strip = Some(3);
        let c = p.add_channel("Kit", Sound::Kit(kit));
        p.channels[c].strip = 1;
        p.patterns[0].notes[c] =
            [(36, 200), (38, 240), (46, 96), (42, 120)].map(|(k, at)| super::super::Note::new(at, 24, k, 100)).to_vec();
        assert_eq!(heard_on(&p, c), [1, 3]);
        let mut several = p.clone();
        (several.channels[4].outputs, several.strips[3].solo) = (vec![3], true);
        assert_eq!(heard_on(&several, 4), [3], "an instrument's second output, heard alone");
        // Its kick ducks the snare's strip, there in a stem too.
        p.strips[3].inserts[0] = super::super::Insert { key: Some(Ear::Channel(c)), ..super::super::Insert::new(6) };
        assert_eq!(add_up(&p, &d), (5, 3));
        // The drums sent through it too: what plays by itself in a stem is ducked as it is among the rest.
        let mut through = p.clone();
        (through.strips[1].sends, through.strips[0].volume) =
            (vec![super::super::SendTo { to: 3, level: 0.5, pre: false }], 0.25);
        add_up(&through, &d);
        p.strips[3].solo = true;
        assert_eq!(heard_on(&p, c), [3], "with its strip alone heard, so is the snare");
        (p.strips[3].solo, p.strips[2].solo, p.strips[1].output) = (false, true, 2);
        assert_eq!(heard_on(&p, c), [1], "a strip is heard through the one it feeds");
        // Heard through a send alone, a stem has no more than that of it.
        (p.strips[1].output, p.strips[1].sends) = (0, vec![super::super::SendTo { to: 2, level: 0.5, pre: false }]);
        let solo = |p: &Project, parts, sub: &str| -> f32 {
            let o = Options { parts, formats: only(&[3]), ..Options::default() };
            let all = export(p, &o, 0, &d.join(sub), &Job::default()).unwrap();
            let loud = |f: &PathBuf| sugar_decode::file(f).unwrap().frames.iter().map(|x| x[0] * x[0]).sum::<f32>();
            all.iter().map(loud).sum()
        };
        p.channels[4].mute = true;
        let (mix, part) = (solo(&p, Parts::Mix, "alone"), solo(&p, Parts::Strips, "part"));
        assert!(mix > 0.0 && (part / mix - 1.0).abs() < 0.05, "{part} of {mix}");
        p.channels[4].mute = false;
        (p.strips[2].solo, p.strips[0].solo) = (false, true);
        assert_eq!(heard_on(&p, c), [1, 3], "the master alone is everything");
    }

    #[test]
    fn a_plugins_own_output_that_keys_another_strip_stays_in_its_stem() {
        let mut p = Project::default();
        p.channels[0].outputs = vec![3];
        p.strips[2].inserts[0] = super::super::Insert { key: Some(Ear::Strip(3)), ..super::super::Insert::new(6) };
        let piece = |c: usize| Piece { name: String::new(), channels: vec![c], tracks: Vec::new(), strip: None };
        let mut q = p.clone();
        assert!(only_keying(&mut q, &piece(0)).is_empty() && q.strips[3].output == 0, "the kick's stem has all of it");
        let mut q = p.clone();
        let unheard = only_keying(&mut q, &piece(4));
        let away = q.strips.len() - 1;
        assert_eq!((unheard, q.strips[3].output, q.strips[away].output), (vec![3, away], NOWHERE, NOWHERE));
        assert_eq!((q.channels[0].strip, &q.channels[0].outputs[..], q.channels[1].strip), (away, &[3][..], 1));
    }

    #[test]
    fn a_stem_ducks_under_a_strip_that_is_not_in_it() {
        let duck = studio::fx::EffectKind::ALL.iter().position(|k| *k == studio::fx::EffectKind::Duck).unwrap();
        let mut p = Project::default();
        p.strips[2].inserts[0] =
            super::super::Insert { key: Some(Ear::Strip(1)), ..super::super::Insert::new(duck as u8 + 1) };
        // The drums go on to a bus, and into a room as well: neither is heard in the bass's stem.
        p.strips[1].sends = vec![super::super::SendTo { to: 3, level: 0.5, pre: false }];
        // Under full scale, where the mix is written without the limiter its stems never meet.
        p.strips[0].volume = 0.5;
        p.patterns[0].notes[4] = vec![super::super::Note::new(0, 96, 36, 100)];
        add_up(&p, &dir("ducked"));
    }

    /// The song's stems, by channel and by strip, are together what the mix is; how many of each there are.
    fn add_up(p: &Project, d: &Dir) -> (usize, usize) {
        let wav = |parts, sub: &str| {
            let o =
                Options { parts, formats: only(&[3]).map(|(on, f)| (on, f.with_quality(32))), ..Options::default() };
            export(p, &o, 0, &d.join(sub), &Job::default()).unwrap()
        };
        let mix = sugar_decode::file(&wav(Parts::Mix, "mix")[0]).unwrap().frames;
        let (channels, strips) = (wav(Parts::Channels, "c"), wav(Parts::Strips, "s"));
        let count = (channels.len(), strips.len());
        for files in [channels, strips] {
            let mut sum = vec![0.0f32; mix.len()];
            for f in &files {
                for (a, b) in sum.iter_mut().zip(sugar_decode::file(f).unwrap().frames) {
                    *a += b[0];
                }
            }
            let off = sum.iter().zip(&mix).skip(4800).map(|(a, b)| (a - b[0]).abs()).fold(0.0, f32::max);
            assert!(off < 2e-3, "{} files differ from the mix by {off}", files.len());
        }
        count
    }

    #[test]
    fn levels_are_met_and_nothing_passes_full_scale() {
        let tone = |g: f32| (0..96_000).flat_map(|i| [g * (i as f32 * 0.06).sin(); 2]).collect::<Vec<f32>>();
        let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let mut hot = tone(2.0);
        bring(&mut hot, 48_000, Level::AsMixed);
        assert!(peak(&hot) <= 1.0, "{}", peak(&hot));
        let mut quiet = tone(0.1);
        bring(&mut quiet, 48_000, Level::AsMixed);
        assert_eq!(quiet, tone(0.1), "a mix that fits is left as it is");
        bring(&mut quiet, 48_000, Level::Peak);
        assert!((20.0 * peak(&quiet).log10() + 1.0).abs() < 0.2, "{}", peak(&quiet));
        let mut loud = tone(0.1);
        bring(&mut loud, 48_000, Level::Share);
        let mut m = LoudnessMeter::new(48_000.0);
        loud.as_chunks::<2>().0.iter().for_each(|f| m.push(*f));
        assert!((m.finish().unwrap().lufs - SHARE_LUFS).abs() < 0.5);
    }

    /// How fast a song of 32 channels is written as a mix, as stems and in every format at once.
    #[test]
    #[ignore = "a measurement"]
    fn export_speed() {
        let d = dir("speed");
        let mut p = Project::default();
        for i in 0..27u16 {
            let c = p.add_channel(&format!("C{i}"), super::super::Sound::Preset(i));
            p.channels[c].strip = usize::from(i % 3) + 1;
            for k in 0..16u32 {
                let key = 40 + (i as u8 * 5 + k as u8 * 7) % 36;
                p.patterns[0].notes[c].push(super::super::Note::new(k * STEP, STEP, key, 90));
            }
        }
        p.clips = vec![Clip::new(0, 0, 16 * 64, Kind::Pattern(0))];
        let time = |name: &str, o: Options| {
            let at = std::time::Instant::now();
            let n = export(&p, &o, 0, &d, &Job::default()).unwrap().len();
            let (t, secs) = (at.elapsed().as_secs_f64(), o.size(&p, 0).0);
            eprintln!("{name}: {n} files of {secs:.0} s in {t:.2} s, {:.0}x real time", secs * n as f64 / t);
        };
        time("mix, Opus", Options { tail: Tail::Cut, ..Options::default() });
        time("mix, every format", Options { tail: Tail::Cut, formats: only(&[0, 1, 2, 3, 4]), ..Options::default() });
        time(
            "stems, WAV",
            Options { tail: Tail::Cut, parts: Parts::Channels, formats: only(&[3]), ..Options::default() },
        );
        time(
            "strips, WAV",
            Options { tail: Tail::Cut, parts: Parts::Strips, formats: only(&[3]), ..Options::default() },
        );
    }

    #[test]
    fn a_stopped_export_leaves_nothing_behind() {
        let d = dir("stop");
        let job = Job::default();
        job.cancel.store(true, Ordering::Relaxed);
        let o = Options { parts: Parts::Channels, ..Options::default() };
        assert!(export(&Project::default(), &o, 0, &d, &job).is_err());
        assert_eq!(std::fs::read_dir(&*d).unwrap().count(), 0);
    }

    #[test]
    fn choices_are_kept_and_sizes_told() {
        let o = Options { range: Range::Loop, tail: Tail::Wrap, repeats: 4, rate: 96_000, ..Options::default() };
        assert_eq!(Options::from_json(&o.to_json()), o);
        assert_eq!(Options::from_json(&Value::Null), Options::default());
        let p = Project::default();
        let o = Options { formats: only(&[3]), ..Options::default() };
        let (secs, files, bytes) = o.size(&p, 0);
        assert!((secs - 16.0 * p.seconds_per_step()).abs() < 1e-3 && files == 1);
        assert_eq!(bytes, (secs * 48_000.0 * 6.0) as u64);
        let (_, stems, _) = Options { parts: Parts::Channels, ..o }.size(&p, 0);
        assert_eq!(stems, 3, "the bass plays nothing");
    }
}
