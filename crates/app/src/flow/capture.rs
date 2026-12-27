//! Flow's sampler capture: cuts samples from a song on the song's own grid and form (a vocal hook or a one-word
//! chop, a drum break, a bass riff, a chord stab, a full-mix loop, a reversed cymbal), keeps them in a small bank on
//! the device and picks, by weights it learns from how mixes end, which one to play over a mix and how to fit it.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use djsugar_engine::Audio;
use serde_json::{Value, json};
use sugar_analysis::Key;

use super::lyrics;
use super::structure::{Structure, Take};

/// The bank's own folder is kept under this many bytes, the samples used longest ago going first.
pub const LIMIT: u64 = 50 << 20;
/// The most samples a song gives on its own.
pub const PER_SONG: usize = 8;
/// Bar lengths the deck menu offers.
pub const MENU_BARS: [f64; 4] = [1.0, 2.0, 4.0, 8.0];
const OPUS_RATE: u32 = 48_000;
const BITRATE: u32 = 128_000;
/// Fades at the cut, in seconds, so no sample clicks.
const FADE_IN: f64 = 0.004;
const FADE_OUT: f64 = 0.012;
/// Peak a sample is levelled to (-1 dBFS).
const PEAK: f32 = 0.89;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stem {
    Mix,
    Drums,
    Bass,
    Other,
    Vocal,
}

impl Stem {
    pub const ALL: [Stem; 5] = [Stem::Mix, Stem::Drums, Stem::Bass, Stem::Other, Stem::Vocal];

    pub fn name(self) -> &'static str {
        match self {
            Stem::Mix => "mix",
            Stem::Drums => "drums",
            Stem::Bass => "bass",
            Stem::Other => "other",
            Stem::Vocal => "vocal",
        }
    }

    fn of(s: &str) -> Option<Stem> {
        Stem::ALL.into_iter().find(|t| t.name() == s)
    }

    /// The stem's place among a track's stems, by their names (NI's order when they have none of these).
    fn index(self, names: &[String]) -> Option<usize> {
        let want: &[&str] = match self {
            Stem::Mix => return None,
            Stem::Drums => &["drum"],
            Stem::Bass => &["bass"],
            Stem::Other => &["instru", "other", "synth", "melod"],
            Stem::Vocal => &["vocal", "voice"],
        };
        let found = names.iter().position(|n| want.iter().any(|w| n.to_lowercase().contains(w)));
        found.or(Some(self as usize - 1))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A sung phrase that could stand alone.
    Hook,
    /// One word.
    Chop,
    DrumLoop,
    BassRiff,
    Stab,
    Loop,
    /// A reversed bar that swells into a downbeat.
    Tail,
}

impl Role {
    pub const ALL: [Role; 7] =
        [Role::Hook, Role::Chop, Role::DrumLoop, Role::BassRiff, Role::Stab, Role::Loop, Role::Tail];

    pub fn name(self) -> &'static str {
        match self {
            Role::Hook => "hook",
            Role::Chop => "chop",
            Role::DrumLoop => "drums",
            Role::BassRiff => "bass",
            Role::Stab => "stab",
            Role::Loop => "loop",
            Role::Tail => "tail",
        }
    }

    fn of(s: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|r| r.name() == s)
    }

    /// Whether it plays once rather than round and round.
    pub fn one_shot(self) -> bool {
        matches!(self, Role::Chop | Role::Stab | Role::Tail | Role::Hook)
    }
}

/// What to cut, in the song's seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub from: f64,
    pub to: f64,
    pub stem: Stem,
    pub role: Role,
    pub reverse: bool,
    /// The word a chop says, or the hook's line.
    pub words: String,
}

/// A song's sound to cut from: its frames, or one stem of them.
pub struct Src {
    pub rate: u32,
    pub len: usize,
    get: Box<dyn Fn(usize) -> [f32; 2] + Send + Sync>,
}

impl std::fmt::Debug for Src {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Src").field("rate", &self.rate).field("len", &self.len).finish_non_exhaustive()
    }
}

impl Src {
    pub fn frames(frames: Arc<[[f32; 2]]>, rate: u32) -> Self {
        Src { rate, len: frames.len(), get: Box::new(move |i| frames[i]) }
    }

    /// The track or one of its stems, once they are separated as far as `upto`; None before.
    pub fn audio(audio: &Arc<Audio>, stem: Stem, upto: usize) -> Option<Self> {
        let (rate, len) = (audio.sample_rate, audio.len());
        let a = audio.clone();
        let Some(at) = stem.index(&[]) else {
            return (audio.decoded() >= upto.min(len)).then(|| Src { rate, len, get: Box::new(move |i| a.frame(i)) });
        };
        let stems = audio.stems()?.clone();
        let names: Vec<String> = stems.info.iter().map(|s| s.name.clone()).collect();
        let at = stem.index(&names).unwrap_or(at);
        if at >= stems.count() || stems.decoded() < upto.min(len) {
            return None;
        }
        let mut gains = [0.0; djsugar_engine::stems::MAX_STEMS];
        gains[at] = 1.0;
        Some(Src { rate, len, get: Box::new(move |i| stems.mix(i, &gains, || a.frame(i))) })
    }
}

/// Cuts `spec` out of `src`: faded at both ends, reversed for a tail, levelled; None when it is silent or outside.
pub fn cut(src: &Src, spec: &Spec) -> Option<Vec<[f32; 2]>> {
    let rate = f64::from(src.rate);
    let a = (spec.from.max(0.0) * rate) as usize;
    let b = ((spec.to * rate) as usize).min(src.len);
    if b <= a + 64 {
        return None;
    }
    let mut out: Vec<[f32; 2]> = (a..b).map(|i| (src.get)(i)).collect();
    if spec.reverse {
        out.reverse();
    }
    let peak = out.iter().flatten().fold(0f32, |m, v| m.max(v.abs()));
    if peak < 1e-3 {
        return None;
    }
    let (fi, fo) = ((FADE_IN * rate) as usize, (FADE_OUT * rate) as usize);
    let n = out.len();
    for (i, f) in out.iter_mut().enumerate() {
        let mut g = PEAK / peak;
        if i < fi {
            g *= ease(i as f32 / fi as f32);
        }
        if n - i <= fo {
            g *= ease((n - i) as f32 / fo as f32);
        }
        // A tail swells: quiet at its start, full where it meets the downbeat.
        if spec.reverse {
            g *= (i as f32 / n as f32).powi(2);
        }
        *f = f.map(|v| v * g);
    }
    Some(out)
}

fn ease(x: f32) -> f32 {
    0.5 - 0.5 * (std::f32::consts::PI * x.clamp(0.0, 1.0)).cos()
}

/// What a song offers to cut, from its form, its stems (when it has them) and its timed words.
pub fn plan(s: &Structure, words: Option<&lyrics::Index>, stems: bool) -> Vec<Spec> {
    let bar = s.bar.max(0.1);
    let at = |b: usize| s.seconds(b);
    let mut out = Vec::new();
    let mut add = |from: f64, to: f64, stem: Stem, role: Role, reverse: bool, words: String| {
        if to > from && out.iter().all(|o: &Spec| o.role != role || (o.from - from).abs() > bar) {
            out.push(Spec { from, to, stem, role, reverse, words });
        }
    };
    let mut loops = s.loops.clone();
    loops.sort_by(|a, b| b.score.total_cmp(&a.score));
    for l in loops.iter().take(4) {
        let (from, to) = (at(l.from), at(l.from + l.bars.min(8)));
        match l.take {
            Take::Full => add(from, to, Stem::Mix, Role::Loop, false, String::new()),
            Take::Drums if stems => add(from, to, Stem::Drums, Role::DrumLoop, false, String::new()),
            Take::Instrumental if stems => {
                add(from, at(l.from + l.bars.min(4)), Stem::Bass, Role::BassRiff, false, String::new())
            }
            Take::Acapella if stems => add(from, to, Stem::Vocal, Role::Hook, false, String::new()),
            _ => {}
        }
    }
    if stems {
        for &(a, b) in s.vocals.acapella.iter().take(2) {
            add(at(a), at(b.min(a + 4)), Stem::Vocal, Role::Hook, false, String::new());
        }
    }
    // The loudest section opens on the song's biggest downbeat: a stab and a riff from it, a tail into it.
    if let Some(peak) = s.sections.iter().max_by(|a, b| a.energy.total_cmp(&b.energy)) {
        let d = at(peak.from);
        add((d - bar).max(0.0), d, Stem::Mix, Role::Tail, true, String::new());
        if stems {
            add(d, d + bar / 4.0, Stem::Other, Role::Stab, false, String::new());
            add(d, at(peak.from + 2), Stem::Bass, Role::BassRiff, false, String::new());
            add(d, at(peak.from + 2), Stem::Drums, Role::DrumLoop, false, String::new());
        }
    }
    if let Some(ix) = words.filter(|_| stems) {
        let beat = bar / 4.0;
        let hooks = ix.lines.iter().filter(|l| matches!(l.role, lyrics::Role::Hook | lyrics::Role::Refrain));
        if let Some(line) = hooks.max_by_key(|l| l.repeats) {
            let snap = |t: f64| s.first + ((t - s.first) / beat).round() * beat;
            add(
                snap(line.t0),
                snap(line.t1).min(snap(line.t0) + 4.0 * bar),
                Stem::Vocal,
                Role::Hook,
                false,
                line.text.to_string(),
            );
            if let Some(w) = line.words.iter().filter(|w| w.conf > 0.0).max_by_key(|w| w.norm.chars().count()) {
                add(w.t0, w.t1.max(w.t0 + 0.1), Stem::Vocal, Role::Chop, false, w.text.to_string());
            }
        }
    }
    out.truncate(PER_SONG);
    out
}

/// A cut a DJ asked for off the deck menu: `bars` from the bar the deck plays at `seconds`.
pub fn manual(s: &Structure, seconds: f64, bars: f64, stem: Stem) -> Spec {
    let bar = (((seconds - s.first) / s.bar.max(0.1)).floor()).max(0.0);
    let from = s.first + bar * s.bar;
    let role = match stem {
        Stem::Mix => Role::Loop,
        Stem::Drums => Role::DrumLoop,
        Stem::Bass => Role::BassRiff,
        Stem::Other if bars < 1.0 => Role::Stab,
        Stem::Other => Role::Loop,
        Stem::Vocal if bars < 1.0 => Role::Chop,
        Stem::Vocal => Role::Hook,
    };
    Spec { from, to: from + bars * s.bar, stem, role, reverse: false, words: String::new() }
}

/// One kept sample and where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Meta {
    pub id: String,
    /// The source song's key in the library, and its name.
    pub song: String,
    pub title: String,
    pub key: Option<Key>,
    pub bpm: f64,
    pub bars: f64,
    pub stem: Stem,
    pub role: Role,
    pub words: String,
    pub bytes: u64,
    pub file: String,
    pub uses: u32,
    /// Seconds since the epoch it was last made or played.
    pub last: u64,
}

impl Meta {
    fn to_json(&self) -> Value {
        json!({"id": self.id, "song": self.song, "title": self.title, "tonic": self.key.map(|k| k.tonic),
            "minor": self.key.is_some_and(|k| k.minor), "bpm": self.bpm, "bars": self.bars, "stem": self.stem.name(),
            "role": self.role.name(), "words": self.words, "bytes": self.bytes, "file": self.file, "uses": self.uses,
            "last": self.last})
    }

    fn from_json(v: &Value) -> Option<Meta> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let n = |k: &str| v.get(k).and_then(Value::as_f64);
        let key =
            n("tonic").map(|t| Key { tonic: t as u8, minor: v.get("minor").and_then(Value::as_bool) == Some(true) });
        Some(Meta {
            id: s("id")?,
            song: s("song")?,
            title: s("title").unwrap_or_default(),
            key,
            bpm: n("bpm")?,
            bars: n("bars")?,
            stem: Stem::of(&s("stem")?)?,
            role: Role::of(&s("role")?)?,
            words: s("words").unwrap_or_default(),
            bytes: n("bytes").unwrap_or(0.0) as u64,
            file: s("file")?,
            uses: n("uses").unwrap_or(0.0) as u32,
            last: n("last").unwrap_or(0.0) as u64,
        })
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The kept samples, with their index, in their own capped folder.
#[derive(Debug, Default)]
pub struct Bank {
    dir: Option<PathBuf>,
    pub items: Vec<Meta>,
}

impl Bank {
    pub fn open(dir: Option<PathBuf>) -> Bank {
        let items = dir
            .as_ref()
            .and_then(|d| std::fs::read(d.join("index.json")).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.as_array().map(|a| a.iter().filter_map(Meta::from_json).collect()))
            .unwrap_or_default();
        Bank { dir, items }
    }

    pub fn path(&self, m: &Meta) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(&m.file))
    }

    pub fn has(&self, song: &str, spec: &Spec) -> bool {
        self.items.iter().any(|m| m.song == song && m.id == id_of(song, spec))
    }

    /// The cuts of `specs` the bank does not hold yet.
    pub fn fresh(&self, song: &str, specs: Vec<Spec>) -> Vec<Spec> {
        specs.into_iter().filter(|spec| !self.has(song, spec)).collect()
    }

    pub fn of_song(&self, song: &str) -> usize {
        self.items.iter().filter(|m| m.song == song).count()
    }

    /// Keeps a cut: written as Ogg Opus, indexed, and the bank trimmed back under [`LIMIT`].
    pub fn put(&mut self, mut m: Meta, frames: &[[f32; 2]], rate: u32) -> Option<Meta> {
        let dir = self.dir.clone()?;
        std::fs::create_dir_all(&dir).ok()?;
        m.file = format!("{}.opus", m.id);
        let bytes = encode(frames, rate).ok()?;
        std::fs::write(dir.join(&m.file), &bytes).ok()?;
        m.bytes = bytes.len() as u64;
        m.last = now();
        self.items.retain(|o| o.id != m.id);
        self.items.push(m.clone());
        self.trim();
        self.save();
        Some(m)
    }

    pub fn used(&mut self, id: &str) {
        if let Some(m) = self.items.iter_mut().find(|m| m.id == id) {
            m.uses += 1;
            m.last = now();
        }
        self.save();
    }

    fn trim(&mut self) {
        self.items.sort_by_key(|m| std::cmp::Reverse(m.last));
        let mut total = 0;
        let keep = self.items.iter().take_while(|m| {
            total += m.bytes;
            total <= LIMIT
        });
        let keep = keep.count();
        for m in self.items.drain(keep..) {
            if let Some(d) = &self.dir {
                let _ = std::fs::remove_file(d.join(&m.file));
            }
        }
    }

    fn save(&self) {
        if let Some(d) = &self.dir {
            let v = Value::Array(self.items.iter().map(Meta::to_json).collect());
            let _ = std::fs::write(d.join("index.json"), v.to_string());
        }
    }
}

pub fn id_of(song: &str, spec: &Spec) -> String {
    let h = crate::ahead::version((song, spec.stem.name(), spec.role.name(), (spec.from * 100.0) as i64));
    format!("{h:016x}")
}

/// 48 kHz Ogg Opus, the sound brought to that rate first.
fn encode(frames: &[[f32; 2]], rate: u32) -> std::io::Result<Vec<u8>> {
    let step = f64::from(rate) / f64::from(OPUS_RATE);
    let n = (frames.len() as f64 / step) as usize;
    let at = |i: usize, c: usize| {
        let x = i as f64 * step;
        let (j, t) = (x as usize, x.fract() as f32);
        let a = frames[j.min(frames.len() - 1)][c];
        a + (frames[(j + 1).min(frames.len() - 1)][c] - a) * t
    };
    let (l, r): (Vec<f32>, Vec<f32>) = (0..n).map(|i| (at(i, 0), at(i, 1))).unzip();
    let mut w = sugar_opus::OggOpusWriter::new(Vec::new(), rate, BITRATE)?;
    w.push(&l, &r)?;
    w.finish()
}

/// The song on the deck a sample would play over.
#[derive(Clone, Debug)]
pub struct Deck<'a> {
    pub song: &'a str,
    pub bpm: f64,
    pub key: Option<Key>,
}

/// How a sample plays over a mix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// One from a song played earlier in the set.
    Callback,
    /// One from the song coming in, over the song going out.
    Tease,
    /// A loop that holds the mix together.
    Bridge,
    /// Another song's drums under this one.
    Redrum,
    Stab,
}

impl Use {
    pub const ALL: [Use; 5] = [Use::Callback, Use::Tease, Use::Bridge, Use::Redrum, Use::Stab];

    fn name(self) -> &'static str {
        match self {
            Use::Callback => "callback",
            Use::Tease => "tease",
            Use::Bridge => "bridge",
            Use::Redrum => "redrum",
            Use::Stab => "stab",
        }
    }
}

/// What a pick is weighed on: fit, set distance, use, length, its start and length in the mix, and its role.
pub const FEATURES: usize = 10 + Role::ALL.len();
/// Feature names, kept with the weights so a grown list maps by name on load.
const BASE_NAMES: [&str; 10] =
    ["bias", "key", "stretch", "callback", "fresh", "bars", "start", "start2", "len", "len2"];

fn feature_name(i: usize) -> String {
    BASE_NAMES.get(i).map_or_else(|| format!("role_{}", Role::ALL[i - BASE_NAMES.len()].name()), |n| (*n).to_owned())
}
/// Tempo ratios beyond this are left out: stretched further, a sample smears.
const STRETCH_SPAN: f64 = 0.35;
/// Where in the mix a layer may start, as a fraction of its window, and how many of its own lengths it may run.
const STARTS: [f64; 4] = [0.0, 0.25, 0.5, 0.75];
const LENGTHS: [f64; 4] = [1.0, 2.0, 4.0, 0.0];

/// Speed (the tempo doubled or halved first, to the nearest) and the semitones that keep the key.
pub fn fit(m: &Meta, d: &Deck) -> Option<(f64, f64)> {
    if m.bpm <= 0.0 || d.bpm <= 0.0 {
        return None;
    }
    let raw = d.bpm / m.bpm;
    let speed = [raw, raw * 2.0, raw / 2.0].into_iter().min_by(|a, b| a.ln().abs().total_cmp(&b.ln().abs()))?;
    if speed.ln().abs() > STRETCH_SPAN {
        return None;
    }
    let shift = |k: Key| (i32::from(k.tonic) + if k.minor { 3 } else { 0 }) % 12;
    let key = match (m.key, d.key) {
        (Some(a), Some(b)) => (shift(b) - shift(a) + 18) % 12 - 6,
        _ => 0,
    };
    Some((speed, f64::from(key)))
}

/// A sample, how and where it would play over `deck` and why.
#[derive(Clone, Debug)]
pub struct Pick {
    pub meta: Meta,
    pub how: Use,
    /// The stretch to the deck's tempo and the shift to its key, made before it plays.
    pub speed: f64,
    pub semitones: f64,
    /// Bars into the mix, and bars long.
    pub start: f64,
    pub len: f64,
    pub features: [f32; FEATURES],
    pub score: f32,
}

/// Every use of a kept sample that fits the deck, at each start and length a `window`-bar mix has room for;
/// `set` is the songs played so far, oldest first.
pub fn candidates(bank: &Bank, deck: &Deck, next: Option<&str>, set: &[String], window: f64) -> Vec<Pick> {
    let mut out = Vec::new();
    let window = window.max(1.0);
    for m in &bank.items {
        let Some((speed, semitones)) = fit(m, deck) else { continue };
        let ago = set.iter().rev().position(|s| *s == m.song);
        for how in Use::ALL {
            let fits = match how {
                Use::Callback => ago.is_some() && m.song != deck.song,
                Use::Tease => next == Some(m.song.as_str()),
                Use::Redrum => m.stem == Stem::Drums && m.song != deck.song,
                Use::Bridge => !m.role.one_shot(),
                Use::Stab => m.role.one_shot(),
            };
            if !fits {
                continue;
            }
            for at in STARTS {
                let start = (at * window).floor();
                for times in LENGTHS {
                    let own = m.bars.max(0.25);
                    let len = if times == 0.0 { window - start } else { own * times };
                    let one = m.role.one_shot() && times != 1.0;
                    if one || len <= 0.0 || start + len > window + 1e-6 {
                        continue;
                    }
                    let mut f = [0f32; FEATURES];
                    f[0] = 1.0;
                    f[1] = 1.0 - (semitones.abs() / 6.0) as f32;
                    f[2] = 1.0 - (speed.ln().abs() / STRETCH_SPAN) as f32;
                    f[3] = ago.map_or(0.0, |a| 1.0 / (1.0 + a as f32));
                    f[4] = 1.0 / (1.0 + m.uses as f32);
                    f[5] = (m.bars as f32 / 8.0).min(1.0);
                    let (s, l) = ((start / window) as f32, (len / window) as f32);
                    f[6..10].copy_from_slice(&[s, s * s, l, l * l]);
                    f[10 + Role::ALL.iter().position(|r| *r == m.role).unwrap_or(0)] = 1.0;
                    out.push(Pick { meta: m.clone(), how, speed, semitones, start, len, features: f, score: 0.0 });
                }
            }
        }
    }
    out
}

/// Weights per use, learnt online from how the mixes they played in ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Learner {
    pub w: [[f32; FEATURES]; Use::ALL.len()],
}

const LEARN_RATE: f32 = 0.08;

impl Learner {
    pub fn score(&self, p: &Pick) -> f32 {
        let w = &self.w[p.how as usize];
        let z: f32 = w.iter().zip(&p.features).map(|(a, b)| a * b).sum();
        1.0 / (1.0 + (-z).exp())
    }

    /// The pick played in a mix that went well (`good`) or not.
    pub fn learn(&mut self, how: Use, f: &[f32; FEATURES], good: bool) {
        let p = Pick { meta: blank(), how, speed: 1.0, semitones: 0.0, start: 0.0, len: 1.0, features: *f, score: 0.0 };
        let err = f32::from(u8::from(good)) - self.score(&p);
        for (w, x) in self.w[how as usize].iter_mut().zip(f) {
            *w += LEARN_RATE * err * x;
        }
    }

    /// The best pick by its weights, with a little noise from `seed` so new uses get tried; None when no pick
    /// scores above an even chance more than the noise allows.
    pub fn choose(&self, mut picks: Vec<Pick>, seed: u64) -> Option<Pick> {
        for (i, p) in picks.iter_mut().enumerate() {
            let noise = crate::ahead::version((seed, i)) % 1000;
            p.score = self.score(p) + (noise as f32 / 1000.0 - 0.5) * 0.3;
        }
        picks.into_iter().filter(|p| p.score > 0.42).max_by(|a, b| a.score.total_cmp(&b.score))
    }

    fn to_json(&self) -> Value {
        let names: Vec<String> = (0..FEATURES).map(feature_name).collect();
        let uses: serde_json::Map<String, Value> = Use::ALL
            .iter()
            .zip(&self.w)
            .map(|(u, r)| (u.name().to_owned(), names.iter().cloned().zip(r.iter().map(|w| json!(w))).collect()))
            .collect();
        json!({ "uses": uses })
    }

    /// Named weights map by name (unknown ones dropped, new ones at priors); the old bare arrays are read
    /// only when their length still matches.
    fn from_json(v: &Value) -> Option<Learner> {
        let mut l = Learner::default();
        if let Some(uses) = v.get("uses").and_then(Value::as_object) {
            for (u, row) in Use::ALL.iter().zip(l.w.iter_mut()) {
                let Some(named) = uses.get(u.name()).and_then(Value::as_object) else { continue };
                for (i, w) in row.iter_mut().enumerate() {
                    if let Some(x) = named.get(&feature_name(i)).and_then(Value::as_f64) {
                        *w = x as f32;
                    }
                }
            }
            return Some(l);
        }
        let rows = v.as_array()?;
        if rows.iter().any(|r| r.as_array().is_none_or(|r| r.len() != FEATURES)) {
            return Some(l);
        }
        for (row, r) in l.w.iter_mut().zip(rows) {
            for (w, x) in row.iter_mut().zip(r.as_array()?) {
                *w = x.as_f64()? as f32;
            }
        }
        Some(l)
    }
}

fn blank() -> Meta {
    Meta {
        id: String::new(),
        song: String::new(),
        title: String::new(),
        key: None,
        bpm: 0.0,
        bars: 0.0,
        stem: Stem::Mix,
        role: Role::Loop,
        words: String::new(),
        bytes: 0,
        file: String::new(),
        uses: 0,
        last: 0,
    }
}

/// The bank, the learner, the songs of this set and the pick waiting on its mix's outcome.
#[derive(Debug, Default)]
pub struct Kept {
    pub bank: Bank,
    pub learner: Learner,
    pub set: Vec<String>,
}

fn dir() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("flow-samples"))
}

pub fn kept() -> &'static Mutex<Kept> {
    static K: OnceLock<Mutex<Kept>> = OnceLock::new();
    K.get_or_init(|| {
        let d = dir();
        let learner = d
            .as_ref()
            .and_then(|d| std::fs::read(d.join("weights.json")).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| Learner::from_json(&v))
            .unwrap_or_default();
        Mutex::new(Kept { bank: Bank::open(d), learner, set: Vec::new() })
    })
}

/// Whether the bank holds any of `song`'s samples already.
pub fn has_song(song: &str) -> bool {
    kept().lock().is_ok_and(|k| k.bank.of_song(song) > 0)
}

/// A song began in the set.
pub fn played(song: &str) {
    if let Ok(mut k) = kept().lock()
        && k.set.last().map(String::as_str) != Some(song)
    {
        k.set.push(song.to_owned());
    }
}

/// Flow's pick of a sample to play over `deck` in a mix to `next` `window` bars long, of use `how` when
/// one fits; it is marked as used.
pub fn pick(deck: &Deck, next: Option<&str>, window: f64, how: Use, seed: u64) -> Option<(Pick, PathBuf)> {
    let mut k = kept().lock().ok()?;
    let picks = candidates(&k.bank, deck, next, &k.set, window);
    let of_use: Vec<_> = picks.iter().filter(|c| c.how == how).cloned().collect();
    let p = k.learner.choose(if of_use.is_empty() { picks } else { of_use }, seed)?;
    let path = k.bank.path(&p.meta)?;
    k.bank.used(&p.meta.id);
    Some((p, path))
}

/// How the mix layer `y` played in ended.
pub fn outcome(y: &Layer, good: bool) {
    let Ok(mut k) = kept().lock() else { return };
    k.learner.learn(y.how, &y.features, good);
    if let Some(d) = dir() {
        let _ = std::fs::write(d.join("weights.json"), k.learner.to_json().to_string());
    }
}

/// A captured sample as one layer of a mix, whole in itself so it stacks with effects, loops and patterns.
#[derive(Clone, Debug)]
pub struct Layer {
    pub deck: usize,
    /// Bars into the mix it starts at, and lasts: learnt candidate parameters (see [`candidates`]).
    pub start: f64,
    pub len: f64,
    /// The sampler slot, given when it is armed (see [`crate::bridge::Bridge::free_slot`]).
    pub slot: Option<usize>,
    /// The kept sample, and where its stretched take is written before it plays.
    pub source: PathBuf,
    pub file: PathBuf,
    pub speed: f64,
    pub semitones: f64,
    pub name: String,
    /// The slot's controls as they are set before it plays.
    pub params: Vec<(&'static str, f64)>,
    pub how: Use,
    pub features: [f32; FEATURES],
}

/// The layer `p` makes over deck `deck`.
pub fn layer(p: &Pick, source: PathBuf, deck: usize) -> Layer {
    let mode = if p.meta.role.one_shot() { djsugar_engine::sampler::ONE_SHOT } else { djsugar_engine::sampler::LOOP };
    let params = vec![("play_mode", f64::from(mode)), ("rate", 0.0), ("pitch_adjust", 0.0), ("pregain", 0.8)];
    let tag = format!("{}-{:.0}-{:.0}", p.meta.id, p.speed * 1000.0, p.semitones);
    let file = stretched_dir().map_or_else(|| source.clone(), |d| d.join(format!("{tag}.opus")));
    Layer {
        deck,
        start: p.start,
        len: p.len,
        slot: None,
        source,
        file,
        speed: p.speed,
        semitones: p.semitones,
        name: format!("flow:{tag}"),
        params,
        how: p.how,
        features: p.features,
    }
}

/// Stretched takes, a few at a time: they are made again whenever they are wanted.
fn stretched_dir() -> Option<PathBuf> {
    dir().map(|d| d.join("stretched"))
}

/// Whether the layer's take is a stretch of its own still to make.
pub fn needs_stretch(y: &Layer) -> bool {
    y.file != y.source && !y.file.is_file()
}

/// Writes the layer's take: its sample brought to the deck's tempo and key with the deck's own key-lock
/// stretcher; run on a background thread.
pub fn render(y: &Layer) -> bool {
    if !needs_stretch(y) {
        return true;
    }
    let Ok(t) = sugar_decode::file(&y.source) else { return false };
    let out = djsugar_engine::offline_stretch::stretch(&t.frames, t.rate, y.speed, y.semitones);
    let Some(d) = stretched_dir() else { return false };
    let _ = std::fs::create_dir_all(&d);
    // Old takes go: the folder holds only the last few.
    if let Ok(rd) = std::fs::read_dir(&d) {
        let mut old: Vec<_> =
            rd.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
        old.sort();
        for (_, p) in old.iter().rev().skip(8) {
            let _ = std::fs::remove_file(p);
        }
    }
    let tmp = y.file.with_extension("part");
    encode(&out, t.rate).is_ok_and(|b| std::fs::write(&tmp, b).is_ok() && std::fs::rename(&tmp, &y.file).is_ok())
}

/// The song a cut comes from, for its tags.
#[derive(Clone, Debug)]
pub struct Song {
    pub key: String,
    pub title: String,
    pub bpm: f64,
    pub tonic: Option<Key>,
}

/// Cuts and keeps `specs` from `song`, skipping ones already kept; run off the screen's and the audio's threads.
pub fn capture(song: &Song, s: &Structure, specs: &[Spec], src: &dyn Fn(Stem) -> Option<Src>) -> Vec<Meta> {
    let mut made = Vec::new();
    for spec in specs {
        if kept().lock().is_ok_and(|k| k.bank.has(&song.key, spec)) {
            continue;
        }
        let Some(from) = src(spec.stem) else { continue };
        let Some(frames) = cut(&from, spec) else { continue };
        let m = Meta {
            id: id_of(&song.key, spec),
            song: song.key.clone(),
            title: song.title.clone(),
            key: song.tonic,
            bpm: song.bpm,
            bars: (spec.to - spec.from) / s.bar.max(0.1),
            stem: spec.stem,
            role: spec.role,
            words: spec.words.clone(),
            ..blank()
        };
        if let Some(m) = kept().lock().ok().and_then(|mut k| k.bank.put(m, &frames, from.rate)) {
            made.push(m);
        }
    }
    made
}

/// Bars of lead-in kept around a region separated alone, so the model hears what comes before.
const REGION_PAD: f64 = 1.0;
/// How long a region's separation may wait for the model.
const REGION_WAIT: std::time::Duration = std::time::Duration::from_secs(90);

/// Words heard in a separated vocal region (its frames, rate and start in the song): the song's lyric index with
/// them timed and the region's level, None when nothing more was placed.
pub type Heard = dyn Fn(&[[f32; 2]], u32, f64) -> Option<lyrics::Index>;

/// Cuts from a decoded song readied ahead: its full-mix loops and tails at once, then each stem cut from its own
/// few bars, separated alone on the chip; only the cut is kept.
pub fn capture_frames(
    song: &Song,
    s: &Structure,
    frames: Arc<[[f32; 2]]>,
    rate: u32,
    words: Option<&lyrics::Index>,
    heard: Option<&Heard>,
) -> Vec<Meta> {
    if kept().lock().is_ok_and(|k| k.bank.of_song(&song.key) >= PER_SONG) {
        return Vec::new();
    }
    let specs = plan(s, words, true);
    let (mix, stems): (Vec<Spec>, Vec<Spec>) = specs.into_iter().partition(|p| p.stem == Stem::Mix);
    let mut made = capture(song, s, &mix, &|_| Some(Src::frames(frames.clone(), rate)));
    let began = std::time::Instant::now();
    for spec in stems {
        if kept().lock().is_ok_and(|k| k.bank.has(&song.key, &spec)) {
            continue;
        }
        let pad = REGION_PAD * s.bar.max(0.1);
        let a = ((spec.from - pad).max(0.0) * f64::from(rate)) as usize;
        let b = (((spec.to + pad) * f64::from(rate)) as usize).min(frames.len());
        if b <= a {
            continue;
        }
        let region = Arc::new(Audio::from_slice(rate, &frames[a..b]));
        let on_time = || began.elapsed() < REGION_WAIT;
        if djsugar_engine::separation::separate_fast(&region, 0, on_time).is_err() || !on_time() {
            break;
        }
        let shift = a as f64 / f64::from(rate);
        let local = Spec { from: spec.from - shift, to: spec.to - shift, ..spec.clone() };
        let id = id_of(&song.key, &spec);
        let vocal = |stem| Src::audio(&region, stem, region.len());
        let mut kept_as: Vec<(Meta, String)> =
            capture(song, s, std::slice::from_ref(&local), &vocal).into_iter().map(|m| (m, id.clone())).collect();
        // The hook's words timed in its own separated bars, and its one-word chop cut from them.
        let timed = heard.filter(|_| spec.role == Role::Hook).and_then(|h| {
            let v = vocal(Stem::Vocal)?;
            let frames: Vec<[f32; 2]> = (0..v.len).map(|i| (v.get)(i)).collect();
            h(&frames, rate, shift)
        });
        for chop in timed.map(|ix| plan(s, Some(&ix), true)).unwrap_or_default() {
            let inside = chop.from >= shift && chop.to <= shift + region.len() as f64 / f64::from(rate);
            if chop.role == Role::Chop && inside && !kept().lock().is_ok_and(|k| k.bank.has(&song.key, &chop)) {
                let local = Spec { from: chop.from - shift, to: chop.to - shift, ..chop.clone() };
                let id = id_of(&song.key, &chop);
                kept_as.extend(
                    capture(song, s, std::slice::from_ref(&local), &vocal).into_iter().map(|m| (m, id.clone())),
                );
            }
        }
        for (mut m, id) in kept_as {
            // Kept under the song's own times, so it is found again rather than cut twice.
            if let Ok(mut k) = kept().lock()
                && let Some(o) = k.bank.items.iter_mut().find(|o| o.id == m.id)
            {
                o.id.clone_from(&id);
                m.id = id.clone();
                k.bank.save();
            }
            made.push(m);
        }
    }
    made
}

/// Cuts from a song on a deck, from its stems once they are separated and its words; `specs` for the DJ's own.
pub fn capture_audio(
    song: &Song,
    s: &Structure,
    audio: &Arc<Audio>,
    words: Option<&lyrics::Index>,
    specs: Option<Vec<Spec>>,
) -> Option<Vec<Meta>> {
    let stems = audio.stems().is_some_and(|st| st.is_complete());
    let specs = specs.unwrap_or_else(|| plan(s, words, stems));
    // None when every cut is kept already: each mix start asked both songs again and logged 0 samples.
    let specs = kept().lock().ok()?.bank.fresh(&song.key, specs);
    (!specs.is_empty()).then(|| capture(song, s, &specs, &|stem| Src::audio(audio, stem, audio.len())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Structure {
        Structure { bar: 2.0, first: 0.0, ..Structure::default() }
    }

    #[test]
    fn a_cut_is_faded_and_levelled() {
        let frames: Vec<[f32; 2]> = (0..48_000).map(|i| [0.25 * (i as f32 * 0.05).sin(); 2]).collect();
        let src = Src::frames(frames.into(), 48_000);
        let spec = manual(&form(), 0.3, 0.5, Stem::Mix);
        let out = cut(&src, &spec).unwrap();
        assert_eq!(out.len(), 48_000);
        assert!(out[0][0].abs() < 1e-3 && out[out.len() - 1][0].abs() < 1e-3);
        let peak = out.iter().flatten().fold(0f32, |m, v| m.max(v.abs()));
        assert!((peak - PEAK).abs() < 0.02);
    }

    /// The log's 'flow capture: 0 samples' at each mix start: cuts the bank holds are not asked again.
    #[test]
    fn cuts_kept_already_are_not_cut_again() {
        let spec = manual(&form(), 0.3, 0.5, Stem::Mix);
        let other = manual(&form(), 8.0, 1.0, Stem::Mix);
        let bank = Bank { dir: None, items: vec![Meta { song: "s".into(), id: id_of("s", &spec), ..blank() }] };
        assert!(bank.fresh("s", vec![spec.clone()]).is_empty());
        assert_eq!(bank.fresh("s", vec![spec.clone(), other.clone()]).len(), 1);
        assert_eq!(bank.fresh("t", vec![spec]).len(), 1);
    }

    #[test]
    fn a_sample_fits_the_deck_in_tempo_and_key() {
        let m = Meta { bpm: 124.0, key: Some(Key { tonic: 0, minor: false }), ..blank() };
        let d = Deck { song: "x", bpm: 128.0, key: Some(Key { tonic: 9, minor: true }) };
        let (speed, semis) = fit(&m, &d).unwrap();
        assert!((speed - 128.0 / 124.0).abs() < 1e-9);
        assert_eq!(semis, 0.0);
        assert!(fit(&Meta { bpm: 100.0, ..m.clone() }, &d).is_some());
        // Folded by octaves no ratio is past the span: 85 plays at half time, 128 / 170.
        assert!(fit(&Meta { bpm: 85.0, ..m.clone() }, &d).is_some_and(|(s, _)| (s - 128.0 / 170.0).abs() < 1e-9));
        assert!(fit(&Meta { bpm: 0.0, ..m.clone() }, &d).is_none());
        assert!(fit(&Meta { bpm: 64.0, ..m }, &d).is_some());
    }

    #[test]
    fn weights_map_by_name() {
        let mut l = Learner::default();
        l.w[1][3] = 0.5;
        assert_eq!(Learner::from_json(&l.to_json()), Some(l.clone()));
        let mut v = l.to_json();
        v["uses"]["tease"]["gone"] = json!(9.0);
        v["uses"]["tease"].as_object_mut().unwrap().remove("bias");
        assert_eq!(Learner::from_json(&v), Some(l));
        let short = json!([[1.0, 2.0]]);
        assert_eq!(Learner::from_json(&short), Some(Learner::default()));
    }

    #[test]
    fn the_learner_follows_the_outcomes() {
        let mut l = Learner::default();
        let f = [1.0; FEATURES];
        for _ in 0..50 {
            l.learn(Use::Tease, &f, true);
            l.learn(Use::Stab, &f, false);
        }
        let p = |how| Pick {
            meta: blank(),
            how,
            speed: 1.0,
            semitones: 0.0,
            start: 0.0,
            len: 1.0,
            features: f,
            score: 0.0,
        };
        assert!(l.score(&p(Use::Tease)) > 0.8 && l.score(&p(Use::Stab)) < 0.2);
    }

    #[test]
    fn starts_and_lengths_are_candidates() {
        let mut bank = Bank::default();
        bank.items.push(Meta { id: "a".into(), song: "s".into(), bpm: 120.0, bars: 2.0, ..blank() });
        let d = Deck { song: "t", bpm: 120.0, key: None };
        let picks = candidates(&bank, &d, None, &[], 16.0);
        assert!(picks.iter().any(|p| p.start == 8.0) && picks.iter().any(|p| p.len == 16.0));
        assert!(picks.iter().all(|p| p.start + p.len <= 16.0));
    }

    #[test]
    fn metadata_round_trips() {
        let m = Meta {
            id: "a".into(),
            song: "s".into(),
            key: Some(Key { tonic: 4, minor: true }),
            bpm: 120.0,
            bars: 2.0,
            file: "a.opus".into(),
            ..blank()
        };
        assert_eq!(Meta::from_json(&m.to_json()), Some(m));
    }

    #[test]
    fn opus_is_written() {
        let frames = vec![[0.1f32, -0.1]; 44_100];
        let b = encode(&frames, 44_100).unwrap();
        assert!(b.starts_with(b"OggS") && b.len() > 1000);
    }
}
