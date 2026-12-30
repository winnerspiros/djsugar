//! A song's form for Flow: its sections named (intro, verse, chorus, drop and on) from a bar self-similarity
//! matrix cut on phrase lines, the loops that close seamlessly, where it is sung, and the best cues in and out.
//! Pure and quick from the analysis already kept; cached on disk beside it.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use djsugar_engine::lyrics as lrc;
use djsugar_engine::phrases::Phrase;
use serde_json::{Value, json};
use sugar_analysis::Grid;

/// Bars a phrase is cut on.
const PHRASE: usize = 8;
/// Loop lengths tried, in bars.
pub const LOOP_BARS: [usize; 5] = [1, 2, 4, 8, 16];
/// Loops kept per length and per take.
const KEEP: usize = 4;

/// One bar heard, each 0 to 1: what the caller has of the analysis and stems.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BarIn {
    pub level: f32,
    /// Low, mid and high band.
    pub bands: [f32; 3],
    /// Drums, bass, vocals, other: the stems' levels where separated.
    pub stems: Option<[f32; 4]>,
    pub chroma: Option<[f32; 12]>,
    /// Onsets a beat, 0 to 1.
    pub onsets: f32,
    /// How likely singing is heard, from the vocal stem or the mid band.
    pub vocal: f32,
    /// The timbre: mel cepstra 1 to [`MFCC`], each set against the song's own mean and spread.
    pub timbre: Option<[f32; MFCC]>,
}

/// Mel cepstra a bar keeps.
pub const MFCC: usize = 12;

/// A song to read: its bars from `first` seconds, each `bar` long, and its lyrics where known.
#[derive(Clone, Debug, Default)]
pub struct Input<'a> {
    pub bar: f64,
    pub first: f64,
    pub bars: Vec<BarIn>,
    /// Each word's start and end, in seconds.
    pub words: &'a [(f64, f64)],
    /// Each lyric line's start, end and folded text.
    pub lines: &'a [(f64, f64, &'a str)],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Label {
    Intro,
    Verse,
    PreChorus,
    Chorus,
    Build,
    Drop,
    Break,
    Bridge,
    Outro,
}

impl Label {
    pub const ALL: [Label; 9] = [
        Label::Intro,
        Label::Verse,
        Label::PreChorus,
        Label::Chorus,
        Label::Build,
        Label::Drop,
        Label::Break,
        Label::Bridge,
        Label::Outro,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Label::Intro => "intro",
            Label::Verse => "verse",
            Label::PreChorus => "pre-chorus",
            Label::Chorus => "chorus",
            Label::Build => "build",
            Label::Drop => "drop",
            Label::Break => "break",
            Label::Bridge => "bridge",
            Label::Outro => "outro",
        }
    }

    /// What the deck writes on its band.
    pub fn short(self) -> &'static str {
        match self {
            Label::Intro => "Intro",
            Label::Verse => "Verse",
            Label::PreChorus => "Pre",
            Label::Chorus => "Chorus",
            Label::Build => "Build",
            Label::Drop => "Drop",
            Label::Break => "Break",
            Label::Bridge => "Bridge",
            Label::Outro => "Outro",
        }
    }

    fn parse(s: &str) -> Option<Label> {
        Label::ALL.into_iter().find(|l| l.name() == s)
    }

    /// The band drawn under the deck's waveform, as RGB.
    pub fn colour(self) -> u32 {
        match self {
            Label::Intro | Label::Outro => 0x5a6b7d,
            Label::Verse => 0x3d7dd8,
            Label::PreChorus => 0x8a6fd8,
            Label::Chorus => 0xe0a030,
            Label::Build => 0xd86f3d,
            Label::Drop => 0xe04848,
            Label::Break => 0x3db89a,
            Label::Bridge => 0xa05ab8,
        }
    }
}

/// How an intro or outro would mix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Beat,
    Ambient,
    Vocal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// Bars, end exclusive.
    pub from: usize,
    pub to: usize,
    pub label: Label,
    pub confidence: f32,
    /// Sections of one group repeat each other.
    pub group: usize,
    pub energy: f32,
    pub vocal: f32,
    /// For intros and outros.
    pub edge: Option<Edge>,
    /// Lyric lines sung in it, by index.
    pub lines: (usize, usize),
}

/// What a loop plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Take {
    Full,
    Drums,
    Instrumental,
    Acapella,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Loop {
    pub from: usize,
    pub bars: usize,
    pub take: Take,
    pub score: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VocalMap {
    pub sung: Vec<bool>,
    /// Bar ranges whose voice could stand alone.
    pub acapella: Vec<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cue {
    pub bar: usize,
    /// In seconds.
    pub at: f64,
    pub mix_in: bool,
    pub score: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Structure {
    pub bar: f64,
    pub first: f64,
    pub sections: Vec<Section>,
    pub loops: Vec<Loop>,
    pub vocals: VocalMap,
    pub cues: Vec<Cue>,
    /// Who named the sections: "rules" or a model's name.
    pub source: String,
    /// Each bar's pitch classes (0 to 255), kept so the form can be read again without the sound.
    pub chroma: Vec<[u8; 12]>,
}

impl Structure {
    pub fn seconds(&self, bar: usize) -> f64 {
        self.first + bar as f64 * self.bar
    }

    /// Its sections as phrase lines from its own first downbeat, so Flow plans on the form it shows and logs.
    pub fn phrases(&self) -> Vec<Phrase> {
        use djsugar_engine::phrases::PhraseKind as K;
        let kind = |l: Label| match l {
            Label::Intro => K::Intro,
            Label::Verse | Label::PreChorus => K::Verse,
            Label::Chorus => K::Chorus,
            Label::Build => K::Build,
            Label::Drop => K::Drop,
            Label::Break | Label::Bridge => K::Breakdown,
            Label::Outro => K::Outro,
        };
        let at = |s: &Section| Phrase { start: self.seconds(s.from), kind: kind(s.label), energy: 0 };
        self.sections.iter().map(at).collect()
    }

    /// Where a DJ may leave the song: the ends of its choruses and drops, in seconds, first first.
    pub fn hook_ends(&self) -> Vec<f64> {
        let hooks = self.sections.iter().filter(|s| matches!(s.label, Label::Chorus | Label::Drop));
        hooks.map(|s| self.seconds(s.to)).collect()
    }

    pub fn at(&self, seconds: f64) -> Option<&Section> {
        let b = ((seconds - self.first) / self.bar.max(1e-3)).floor();
        (b >= 0.0).then(|| self.sections.iter().find(|s| (s.from..s.to).contains(&(b as usize)))).flatten()
    }
}

/// A learned namer may take over the labels later; it gets the bars and the cut and returns one per section.
pub trait Namer: Send + Sync {
    fn name(&self) -> &str;
    fn label(&self, bars: &[BarIn], cuts: &[usize]) -> Option<Vec<(Label, f32)>>;
}

fn feature(b: &BarIn) -> Vec<f32> {
    let mut v = vec![b.level, b.bands[0], b.bands[1], b.bands[2], b.onsets, b.vocal];
    if let Some(s) = b.stems {
        v.extend(s);
    }
    if let Some(c) = b.chroma {
        v.extend(c.iter().map(|x| x * 0.5));
    }
    if let Some(t) = b.timbre {
        v.extend(t.iter().map(|x| 0.5 + 0.25 * x.clamp(-2.0, 2.0)));
    }
    v
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let (mut d, mut x, mut y) = (0f32, 0f32, 0f32);
    for (p, q) in a.iter().zip(b) {
        d += p * q;
        x += p * p;
        y += q * q;
    }
    if x < 1e-9 || y < 1e-9 { f32::from(x < 1e-9 && y < 1e-9) } else { d / (x * y).sqrt() }
}

/// The bar self-similarity matrix, row by row.
pub fn ssm(bars: &[BarIn]) -> Vec<Vec<f32>> {
    let f: Vec<Vec<f32>> = bars.iter().map(feature).collect();
    f.iter().map(|a| f.iter().map(|b| cosine(a, b)).collect()).collect()
}

/// Foote novelty with a checkerboard `k` bars a side.
fn novelty(m: &[Vec<f32>], k: usize) -> Vec<f32> {
    let n = m.len();
    (0..n)
        .map(|i| {
            let (lo, hi) = (i.saturating_sub(k), (i + k).min(n));
            let mut s = 0f32;
            for (a, row) in m[lo..hi].iter().enumerate() {
                for (b, v) in row[lo..hi].iter().enumerate() {
                    let sign = if (a + lo < i) == (b + lo < i) { 1.0 } else { -1.0 };
                    s += sign * v;
                }
            }
            s
        })
        .collect()
}

/// Section cuts on phrase lines: every 8 bars where the novelty peaks, the level jumps, the next 8 bars sound
/// unlike the last 8, or the sung lines change; never more than 16 bars without one.
fn cuts(m: &[Vec<f32>], bars: &[BarIn], line_at: &[Option<usize>]) -> Vec<usize> {
    let n = m.len();
    let nov = novelty(m, 4);
    let top = nov.iter().copied().fold(0.0, f32::max).max(1e-6);
    // The phrase lines' phase: the bar offset whose 8-bar lines meet the most novelty and new sung lines.
    let starts = |k: usize| f32::from(u8::from(k > 0 && line_at.get(k).copied().flatten() != line_at[k - 1]));
    let phase = (0..PHRASE)
        .max_by(|&x, &y| {
            let at = |p: usize| {
                (p..n)
                    .step_by(PHRASE)
                    .map(|k| nov[k] / top + if line_at.is_empty() { 0.0 } else { 0.2 * starts(k) })
                    .sum::<f32>()
            };
            at(x).total_cmp(&at(y)).then(y.cmp(&x))
        })
        .unwrap_or(0);
    let mut cuts = vec![0];
    let mut at = if phase >= 2 { phase } else { phase + PHRASE };
    while at < n {
        let jump = (bars[at].level - bars[at - 1].level).abs();
        let alone = at + PHRASE / 2 > n;
        let next = (at, (at + PHRASE).min(n));
        let unlike = alike(m, (at.saturating_sub(PHRASE), at), next) < 0.95;
        let words = |r: std::ops::Range<usize>| {
            let mut g: Vec<usize> = line_at[r].iter().flatten().copied().collect();
            g.sort_unstable();
            g.dedup();
            g
        };
        let sung_new = !line_at.is_empty() && {
            let (x, y) = (words(at.saturating_sub(PHRASE)..at), words(next.0..next.1));
            !x.is_empty() && !y.is_empty() && !x.iter().any(|g| y.contains(g))
        };
        let far = at - cuts[cuts.len() - 1] >= 16;
        if !alone && (nov[at] / top > 0.35 || jump > 0.25 || unlike || sung_new || far) {
            cuts.push(at);
        }
        at += PHRASE;
    }
    cuts.push(n);
    cuts
}

fn mean(xs: impl Iterator<Item = f32>) -> f32 {
    let (s, n) = xs.fold((0f32, 0usize), |(s, n), x| (s + x, n + 1));
    if n == 0 { 0.0 } else { s / n as f32 }
}

fn drums(b: &BarIn) -> f32 {
    b.stems.map_or(b.bands[0] * 0.6 + b.onsets * 0.4, |s| s[0])
}

fn others(b: &BarIn) -> f32 {
    b.stems.map_or(b.bands[0].max(b.bands[2]), |s| s[1].max(s[3]))
}

/// Similarity of two sections laid bar on bar, the better of no lag and a bar's lag either way.
fn alike(m: &[Vec<f32>], a: (usize, usize), b: (usize, usize)) -> f32 {
    let len = (a.1 - a.0).min(b.1 - b.0);
    let n = m.len();
    let at = |lag: isize| {
        let start = b.0 as isize + lag;
        if start < 0 || start as usize + len > n || len == 0 {
            return 0.0;
        }
        mean((0..len).map(|i| m[a.0 + i][start as usize + i]))
    };
    at(0).max(at(-1)).max(at(1))
}

/// The low end heard in a bar: its level times its low band's share.
fn low(b: &BarIn) -> f32 {
    b.level * b.bands[0]
}

/// Cuts with the eight bars before each drop (low end back by a third, and louder) kept apart as its build.
fn before_drops(bars: &[BarIn], mut cut: Vec<usize>) -> Vec<usize> {
    let span = |a: usize, b: usize, f: fn(&BarIn) -> f32| mean(bars[a..b].iter().map(f));
    let level = |b: &BarIn| b.level;
    let builds: Vec<usize> = cut
        .windows(3)
        .filter(|w| w[1] - w[0] > PHRASE && w[2] - w[1] >= 4)
        .filter(|w| {
            let (c, end) = (w[1], (w[1] + PHRASE).min(w[2]));
            span(c, end, low) > span(c - PHRASE, c, low) * 1.3 && span(c, end, level) > span(c - PHRASE, c, level)
        })
        .map(|w| w[1] - PHRASE)
        .collect();
    cut.extend(builds);
    cut.sort_unstable();
    cut.dedup();
    cut
}

/// Each section's name. Loud with a strong low end is the hook (a chorus where sung, else a drop); quiet or
/// thin in the low end a break, or a verse where sung. Songs barely sung (most dance music) have no verses.
#[allow(clippy::too_many_arguments)]
fn name(
    bars: &[BarIn],
    spans: &[(usize, usize)],
    energy: &[f32],
    vocal: &[f32],
    beat: &[f32],
    usual_beat: f32,
    group: &[usize],
    hook: Option<usize>,
    loud: f32,
) -> Vec<(Label, f32)> {
    let top_quarter = |mut v: Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v.get(((v.len() as f32 - 1.0) * 0.75) as usize).copied().unwrap_or(0.0)
    };
    let hi = top_quarter(bars.iter().map(|b| b.level / loud).collect());
    let low_hi = top_quarter(bars.iter().map(|b| low(b) / loud).collect());
    let lows: Vec<f32> = spans.iter().map(|&(a, b)| mean(bars[a..b].iter().map(low)) / loud).collect();
    let sung = mean(vocal.iter().copied()) > 0.2;
    let n = spans.len();
    let last = n - 1;
    let peak = |i: usize| energy[i] >= hi * 0.9 && lows[i] >= low_hi * 0.75;
    let quiet = |i: usize| energy[i] < hi * 0.7 || lows[i] < low_hi * 0.5;
    let count = |g: usize| group.iter().filter(|&&x| x == g).count();
    let mut out: Vec<(Label, f32)> = (0..n)
        .map(|i| {
            if i == 0 && !peak(i) {
                (Label::Intro, 0.8)
            } else if i == last && !peak(i) && n > 2 {
                (Label::Outro, 0.8)
            } else if peak(i) {
                if sung && (vocal[i] > 0.3 || Some(group[i]) == hook) {
                    (Label::Chorus, 0.7)
                } else {
                    (Label::Drop, 0.7)
                }
            } else if sung && Some(group[i]) == hook && energy[i] > 0.6 {
                (Label::Chorus, 0.6)
            } else if quiet(i) || beat[i] < usual_beat * 0.4 {
                if sung && vocal[i] > 0.3 { (Label::Verse, 0.5) } else { (Label::Break, 0.7) }
            } else if !sung {
                (Label::Break, 0.5)
            } else if count(group[i]) == 1 && i > last / 2 && i + 1 < last {
                (Label::Bridge, 0.4)
            } else {
                (Label::Verse, 0.5)
            }
        })
        .collect();
    // What leads into a hook and rises, or holds its low end back, is its build.
    for i in 1..n.saturating_sub(1) {
        let (a, b) = spans[i];
        let into =
            matches!(out[i + 1].0, Label::Drop | Label::Chorus) && !matches!(out[i].0, Label::Drop | Label::Chorus);
        let rise = bars[b - 1].level - bars[a].level > 0.1;
        if into && b - a <= 16 && (rise || lows[i] < lows[i + 1] * 0.7) {
            out[i] = if sung && vocal[i] > 0.3 { (Label::PreChorus, 0.6) } else { (Label::Build, 0.7) };
        }
    }
    out
}

/// Read a song's form. Empty without enough bars.
pub fn read(input: &Input, namer: Option<&dyn Namer>) -> Structure {
    let bars = &input.bars;
    let mut out = Structure { bar: input.bar, first: input.first, source: "rules".into(), ..Default::default() };
    if bars.len() < 4 || input.bar <= 0.0 {
        return out;
    }
    // Timed lyrics say where it is sung, more surely than the mid band; and which line group each bar sings.
    let mut sung_bars;
    let bars = if input.lines.is_empty() {
        bars
    } else {
        sung_bars = bars.clone();
        for (k, b) in sung_bars.iter_mut().enumerate() {
            let (t0, t1) = (input.first + k as f64 * input.bar, input.first + (k + 1) as f64 * input.bar);
            let heard: f64 = input.lines.iter().map(|l| (l.1.min(t1) - l.0.max(t0)).max(0.0)).sum();
            b.vocal = b.vocal.max((heard / input.bar * 1.5).min(1.0) as f32);
        }
        &sung_bars
    };
    let line_at: Vec<Option<usize>> = if input.lines.is_empty() {
        Vec::new()
    } else {
        let mut ids: HashMap<&str, usize> = HashMap::new();
        (0..bars.len())
            .map(|k| {
                let mid = input.first + (k as f64 + 0.5) * input.bar;
                let l = input.lines.iter().find(|l| l.0 <= mid && mid < l.1)?;
                let next = ids.len();
                Some(*ids.entry(l.2).or_insert(next))
            })
            .collect()
    };
    let m = ssm(bars);
    let cut = before_drops(bars, cuts(&m, bars, &line_at));
    let spans: Vec<(usize, usize)> = cut.windows(2).map(|w| (w[0], w[1])).collect();
    let loud = bars.iter().map(|b| b.level).fold(0.0, f32::max).max(1e-4);
    let energy: Vec<f32> = spans.iter().map(|&(a, b)| mean(bars[a..b].iter().map(|x| x.level)) / loud).collect();
    let vocal: Vec<f32> = spans.iter().map(|&(a, b)| mean(bars[a..b].iter().map(|x| x.vocal))).collect();
    let beat: Vec<f32> = spans.iter().map(|&(a, b)| mean(bars[a..b].iter().map(drums))).collect();
    let usual_beat = mean(beat.iter().copied()).max(1e-4);

    // Groups of sections that repeat, and how often each repeats.
    let mut group = vec![usize::MAX; spans.len()];
    let mut next = 0;
    for (i, &si) in spans.iter().enumerate() {
        if group[i] != usize::MAX {
            continue;
        }
        group[i] = next;
        for (j, &sj) in spans.iter().enumerate().skip(i + 1) {
            if group[j] == usize::MAX && alike(&m, si, sj) > 0.93 {
                group[j] = next;
            }
        }
        next += 1;
    }
    let count = |g: usize| group.iter().filter(|&&x| x == g).count();
    // How strongly each section comes back elsewhere: its likeness to the others above a plain resemblance.
    let echo: Vec<f32> = (0..spans.len())
        .map(|i| {
            let s: f32 = (0..spans.len())
                .filter(|&j| j != i && spans[j].1 - spans[j].0 >= 4)
                .map(|j| ((alike(&m, spans[i], spans[j]) - 0.8) / 0.2).clamp(0.0, 1.0))
                .sum();
            (s / 3.0).min(1.0)
        })
        .collect();

    // Lyric lines heard more than once mark the hook.
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for l in input.lines {
        *seen.entry(l.2).or_default() += 1;
    }
    let line_range = |a: usize, b: usize| {
        let (t0, t1) = (input.first + a as f64 * input.bar, input.first + b as f64 * input.bar);
        let first = input.lines.iter().position(|l| l.0 >= t0 && l.0 < t1);
        let last = input.lines.iter().rposition(|l| l.0 >= t0 && l.0 < t1);
        first.zip(last).map_or((0, 0), |(f, l)| (f, l + 1))
    };
    let repeated_lyrics = |a: usize, b: usize| {
        let (f, l) = line_range(a, b);
        let n = (l - f).max(1) as f32;
        input.lines[f..l].iter().filter(|x| seen[x.2] > 1).count() as f32 / n
    };

    // The chorus: the group heard most, loudest and sung, with lyrics that come back.
    let sung_lyrics = !input.lines.is_empty();
    let score = |i: usize| {
        let rep = ((count(group[i]) as f32 - 1.0).min(3.0) / 3.0).max(echo[i]);
        let words = repeated_lyrics(spans[i].0, spans[i].1);
        if sung_lyrics {
            energy[i] * 0.3 + rep * 0.25 + vocal[i].min(1.0) * 0.1 + words * 0.35
        } else {
            energy[i] * 0.4 + rep * 0.4 + vocal[i].min(1.0) * 0.2
        }
    };
    let hook = (0..spans.len()).max_by(|&a, &b| score(a).total_cmp(&score(b))).map(|i| group[i]);
    let mut labels = name(bars, &spans, &energy, &vocal, &beat, usual_beat, &group, hook, loud);
    if let Some(named) = namer.and_then(|n| n.label(bars, &cut).filter(|v| v.len() == spans.len()).map(|v| (n, v))) {
        out.source = named.0.name().into();
        labels = named.1;
    }

    for (i, &(a, b)) in spans.iter().enumerate() {
        let edge = matches!(labels[i].0, Label::Intro | Label::Outro).then(|| {
            if vocal[i] > 0.3 {
                Edge::Vocal
            } else if beat[i] > usual_beat * 0.6 {
                Edge::Beat
            } else {
                Edge::Ambient
            }
        });
        out.sections.push(Section {
            from: a,
            to: b,
            label: labels[i].0,
            confidence: labels[i].1.clamp(0.0, 1.0),
            group: group[i],
            energy: energy[i],
            vocal: vocal[i],
            edge,
            lines: line_range(a, b),
        });
    }
    out.vocals = vocal_map(input);
    out.loops = loops(input, &m, &out.vocals);
    out.cues = cues(&out, bars);
    out
}

/// Words cut by a loop's ends: a word running over a bar line.
fn cuts_word(input: &Input, bar: usize) -> bool {
    let t = input.first + bar as f64 * input.bar;
    input.words.iter().any(|w| w.0 < t - 0.05 && w.1 > t + 0.05)
}

fn vocal_map(input: &Input) -> VocalMap {
    let sung: Vec<bool> = input.bars.iter().map(|b| b.vocal > 0.35).collect();
    let mut acapella = Vec::new();
    let mut i = 0;
    while i < sung.len() {
        if !sung[i] {
            i += 1;
            continue;
        }
        let from = i;
        while i < sung.len() && sung[i] {
            i += 1;
        }
        // Clean when separated, or when the rest is quiet under the voice.
        let clean = input.bars[from..i].iter().all(|b| b.stems.is_some() || others(b) < 0.3);
        if i - from >= 2 && clean && !cuts_word(input, from) && !cuts_word(input, i) {
            acapella.push((from, i));
        }
    }
    VocalMap { sung, acapella }
}

fn loops(input: &Input, m: &[Vec<f32>], vocals: &VocalMap) -> Vec<Loop> {
    let bars = &input.bars;
    let n = bars.len();
    let stems = bars.iter().any(|b| b.stems.is_some());
    let mut out = Vec::new();
    for len in LOOP_BARS {
        for take in [Take::Full, Take::Drums, Take::Instrumental, Take::Acapella] {
            if take != Take::Full && !stems && take != Take::Instrumental {
                continue;
            }
            let mut found: Vec<Loop> = Vec::new();
            let step = len.clamp(1, 4);
            let mut a = 0;
            while a + len <= n {
                let b = a + len;
                // Seamless: the bar after the loop sounds like its first, and it holds steady inside.
                let wrap = if b < n { m[b][a] } else { m[b - 1][a] };
                let steady = mean((a..b).map(|i| m[a][i]));
                let sung = vocals.sung[a..b].iter().filter(|&&s| s).count() as f32 / len as f32;
                let fit = match take {
                    Take::Full => f32::from(!cuts_word(input, a) && !cuts_word(input, b)),
                    Take::Drums => mean(bars[a..b].iter().map(drums)).min(1.0),
                    Take::Instrumental => 1.0 - sung,
                    Take::Acapella => sung * f32::from(!cuts_word(input, a) && !cuts_word(input, b)),
                };
                let score = wrap * 0.45 + steady * 0.25 + fit * 0.3;
                if fit > 0.3 && score > 0.6 {
                    found.push(Loop { from: a, bars: len, take, score });
                }
                a += step;
            }
            found.sort_by(|x, y| y.score.total_cmp(&x.score));
            found.truncate(KEEP);
            out.extend(found);
        }
    }
    out
}

fn cues(s: &Structure, bars: &[BarIn]) -> Vec<Cue> {
    let mut out = Vec::new();
    for sec in &s.sections {
        let quiet_voice = 1.0 - sec.vocal.min(1.0);
        let beat = mean(bars[sec.from..sec.to].iter().map(drums)).min(1.0);
        let (i, o) = match sec.label {
            Label::Intro => (0.9, 0.1),
            Label::Outro => (0.1, 0.9),
            Label::Break => (0.5, 0.6),
            Label::Drop | Label::Chorus => (0.6, 0.3),
            Label::Build => (0.2, 0.3),
            _ => (0.3, 0.4),
        };
        out.push(Cue {
            bar: sec.from,
            at: s.seconds(sec.from),
            mix_in: true,
            score: i * 0.6 + (quiet_voice + beat) * 0.2,
        });
        out.push(Cue {
            bar: sec.from,
            at: s.seconds(sec.from),
            mix_in: false,
            score: o * 0.6 + (quiet_voice + beat) * 0.2,
        });
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out
}

/// Where a song's form is kept: the app's own data, named by the song's path, never beside the music.
fn file(song: &Path) -> Option<PathBuf> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    song.hash(&mut h);
    Some(crate::store::dir()?.join("structure").join(format!("{:016x}.json", h.finish())))
}

/// Which rules named a kept form: one named by older rules is read afresh, not settled onto.
const RULES: &str = "v2:";

/// What the kept form was read from; read again when it changes (new lyrics, a new analysis).
fn sig(frames: usize, stems: bool, input: &Input) -> String {
    format!("{RULES}{frames}:{}:{}:{}:{}", input.bars.len(), input.lines.len(), input.words.len(), u8::from(stems))
}

/// The song's kept form, as read when last loaded, for Flow's songs not on a deck.
pub fn cached(song: &Path) -> Option<Structure> {
    load(&file(song)?).map(|(s, _)| s)
}

/// A form read again (new downbeats, lyrics or stems) keeps the first read's sections and names, each cut
/// moved onto the new read's nearest bar line, so what Flow planned on stays put.
pub fn settled(was: &Structure, now: Structure) -> Structure {
    let bars = now.sections.last().map_or(0, |s| s.to);
    if was.sections.is_empty() || bars == 0 || now.bar <= 0.0 {
        return now;
    }
    let on = |bar: usize| (((was.seconds(bar) - now.first) / now.bar).round().max(0.0) as usize).min(bars);
    let mut sections: Vec<Section> = Vec::with_capacity(was.sections.len());
    for x in &was.sections {
        let (from, to) = (on(x.from), on(x.to));
        if to > from && sections.last().is_none_or(|p: &Section| p.to <= from) {
            sections.push(Section { from, to, ..x.clone() });
        }
    }
    let Some(end) = sections.last_mut() else { return now };
    end.to = bars;
    sections[0].from = 0;
    for i in 1..sections.len() {
        sections[i].from = sections[i - 1].to;
    }
    Structure { sections, source: was.source.clone(), ..now }
}

/// The kept form when read from the same, else read now and kept.
pub fn kept(song: Option<&Path>, frames: usize, stems: bool, input: &Input) -> Structure {
    let at = song.and_then(file);
    let sig = sig(frames, stems, input);
    if let Some((s, was)) = at.as_deref().and_then(load)
        && was == sig
    {
        return s;
    }
    let mut s = read(input, None);
    if let Some((was, _)) = at.as_deref().and_then(load).filter(|w| w.1.starts_with(RULES)) {
        s = settled(&was, s);
    }
    s.chroma = input.bars.iter().map(|b| b.chroma.unwrap_or_default().map(|v| (v * 255.0).round() as u8)).collect();
    if let Some(at) = at
        && at.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok())
    {
        let mut v = to_json(&s);
        v["sig"] = json!(sig);
        let _ = std::fs::write(at, v.to_string());
        crate::small_cache::trim_soon();
    }
    s
}

fn take_name(t: Take) -> &'static str {
    match t {
        Take::Full => "full",
        Take::Drums => "drums",
        Take::Instrumental => "instrumental",
        Take::Acapella => "acapella",
    }
}

fn edge_name(e: Edge) -> &'static str {
    match e {
        Edge::Beat => "beat",
        Edge::Ambient => "ambient",
        Edge::Vocal => "vocal",
    }
}

pub fn to_json(s: &Structure) -> Value {
    json!({
        "v": 2, "bar": s.bar, "first": s.first, "source": s.source,
        "sections": s.sections.iter().map(|x| json!([x.from, x.to, x.label.name(), x.confidence, x.group,
            x.energy, x.vocal, x.edge.map(edge_name), x.lines.0, x.lines.1])).collect::<Vec<_>>(),
        "loops": s.loops.iter().map(|l| json!([l.from, l.bars, take_name(l.take), l.score])).collect::<Vec<_>>(),
        "sung": s.vocals.sung.iter().map(|&b| u8::from(b)).collect::<Vec<_>>(),
        "acapella": s.vocals.acapella,
        "chroma": s.chroma,
        "cues": s.cues.iter().map(|c| json!([c.bar, c.at, c.mix_in, c.score])).collect::<Vec<_>>(),
    })
}

pub fn from_json(v: &Value) -> Option<Structure> {
    if v["v"].as_u64() != Some(2) {
        return None;
    }
    let u = |x: &Value| x.as_u64().map(|n| n as usize);
    let f = |x: &Value| x.as_f64().map(|n| n as f32);
    let mut s = Structure {
        bar: v["bar"].as_f64()?,
        first: v["first"].as_f64()?,
        source: v["source"].as_str()?.to_owned(),
        ..Default::default()
    };
    for x in v["sections"].as_array()? {
        let edge = match x[7].as_str() {
            Some("beat") => Some(Edge::Beat),
            Some("ambient") => Some(Edge::Ambient),
            Some("vocal") => Some(Edge::Vocal),
            _ => None,
        };
        s.sections.push(Section {
            from: u(&x[0])?,
            to: u(&x[1])?,
            label: Label::parse(x[2].as_str()?)?,
            confidence: f(&x[3])?,
            group: u(&x[4])?,
            energy: f(&x[5])?,
            vocal: f(&x[6])?,
            edge,
            lines: (u(&x[8])?, u(&x[9])?),
        });
    }
    for x in v["loops"].as_array()? {
        let take = match x[2].as_str()? {
            "drums" => Take::Drums,
            "instrumental" => Take::Instrumental,
            "acapella" => Take::Acapella,
            _ => Take::Full,
        };
        s.loops.push(Loop { from: u(&x[0])?, bars: u(&x[1])?, take, score: f(&x[3])? });
    }
    s.vocals.sung = v["sung"].as_array()?.iter().map(|b| b.as_u64() == Some(1)).collect();
    for x in v["acapella"].as_array()? {
        s.vocals.acapella.push((u(&x[0])?, u(&x[1])?));
    }
    for x in v["chroma"].as_array().into_iter().flatten() {
        let mut c = [0u8; 12];
        for (o, y) in c.iter_mut().zip(x.as_array()?) {
            *o = y.as_u64()? as u8;
        }
        s.chroma.push(c);
    }
    for x in v["cues"].as_array()? {
        s.cues.push(Cue { bar: u(&x[0])?, at: x[1].as_f64()?, mix_in: x[2].as_bool()?, score: f(&x[3])? });
    }
    Some(s)
}

fn load(path: &Path) -> Option<(Structure, String)> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    crate::small_cache::touch(path);
    Some((from_json(&v)?, v["sig"].as_str().unwrap_or_default().to_owned()))
}

/// The lyrics as the form reads them: each word's span, and each line's span and what it sings, lines alike
/// named alike by the lyric index.
pub fn lyric_spans(lines: &[lrc::Line], grid: Option<Grid>, phrases: &[Phrase]) -> Lyric {
    let song =
        super::lyrics::Song { title: "", artist: "", lines, checked: false, grid, bars: None, phrases, vocal: None };
    let index = super::lyrics::Index::build(&song);
    let words = index.lines.iter().flat_map(|l| l.words.iter().map(|w| (w.t0, w.t1))).collect();
    let lines = index
        .lines
        .iter()
        .map(|l| (l.t0, l.t1, l.group.map_or_else(|| l.text.clone(), |g| format!("#{g}").into())))
        .collect();
    Lyric { words, lines }
}

/// Word and line spans, owned, for [`Input`].
#[derive(Clone, Debug, Default)]
pub struct Lyric {
    pub words: Vec<(f64, f64)>,
    pub lines: Vec<(f64, f64, Box<str>)>,
}

/// Each bar's twelve pitch classes, C first, by Goertzel filters over C3 to B5 on the sound brought to 4 kHz.
pub fn chroma(frames: &[[f32; 2]], rate: u32, first: f64, bar: f64, bars: usize) -> Vec<[f32; 12]> {
    let step = (rate / 4000).max(1) as usize;
    let sr = f64::from(rate) / step as f64;
    let mono: Vec<f32> =
        frames.chunks(step).map(|c| c.iter().map(|f| f[0] + f[1]).sum::<f32>() / (2 * c.len()) as f32).collect();
    let tones: Vec<(usize, f32)> = (48..84)
        .map(|m: i32| {
            let hz = 440.0 * 2f64.powf(f64::from(m - 69) / 12.0);
            (m as usize % 12, (2.0 * (std::f64::consts::TAU * hz / sr).cos()) as f32)
        })
        .collect();
    (0..bars)
        .map(|b| {
            let a = ((first + b as f64 * bar) * sr) as usize;
            let x = mono.get(a..(a + 4096).min(((first + (b + 1) as f64 * bar) * sr) as usize).min(mono.len()));
            let mut c = [0f32; 12];
            for &(pc, k) in &tones {
                let (mut s1, mut s2) = (0f32, 0f32);
                for &v in x.unwrap_or_default() {
                    let s = v + k * s1 - s2;
                    s2 = s1;
                    s1 = s;
                }
                c[pc] += (s1 * s1 + s2 * s2 - k * s1 * s2).max(0.0).sqrt();
            }
            let top = c.iter().copied().fold(0.0, f32::max).max(1e-9);
            c.map(|v| v / top)
        })
        .collect()
}

/// An in-place radix-2 FFT of `re` and `im`, both a power of two long.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let step = -std::f32::consts::TAU / len as f32;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (step * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let (xr, xi) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - xr;
                im[b] = im[a] - xi;
                re[a] += xr;
                im[a] += xi;
            }
        }
        len <<= 1;
    }
}

/// Each bar's timbre: mel cepstra 1 to [`MFCC`] from 26 mel bands over 60 Hz to 5 kHz, four 512-point frames a
/// bar on the sound brought near 11 kHz, then each coefficient set against its mean and spread over the song.
pub fn mfcc(frames: &[[f32; 2]], rate: u32, first: f64, bar: f64, bars: usize) -> Vec<[f32; MFCC]> {
    const N: usize = 512;
    const BANDS: usize = 26;
    let step = (rate / 11_025).max(1) as usize;
    let sr = f64::from(rate) / step as f64;
    let mono: Vec<f32> =
        frames.chunks(step).map(|c| c.iter().map(|f| f[0] + f[1]).sum::<f32>() / (2 * c.len()) as f32).collect();
    let mel = |hz: f64| 2595.0 * (1.0 + hz / 700.0).log10();
    let hz = |m: f64| 700.0 * (10f64.powf(m / 2595.0) - 1.0);
    let (lo, hi) = (mel(60.0), mel(5000.0f64.min(sr / 2.0 - 1.0)));
    let edges: Vec<f64> = (0..BANDS + 2).map(|i| hz(lo + (hi - lo) * i as f64 / (BANDS + 1) as f64)).collect();
    let bin_hz = sr / N as f64;
    let window: Vec<f32> =
        (0..N).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (N - 1) as f32).cos()).collect();
    let mut out: Vec<[f32; MFCC]> = (0..bars)
        .map(|b| {
            let a = ((first + b as f64 * bar) * sr).max(0.0) as usize;
            let e = (((first + (b + 1) as f64 * bar) * sr) as usize).min(mono.len());
            let mut bands = [0f32; BANDS];
            let mut heard = 0;
            for k in 0..4 {
                let at = a + (e.saturating_sub(a + N)) * k / 3;
                let Some(x) = mono.get(at..at + N) else { continue };
                let mut re: Vec<f32> = x.iter().zip(&window).map(|(v, w)| v * w).collect();
                let mut im = vec![0f32; N];
                fft(&mut re, &mut im);
                for (m, band) in bands.iter_mut().enumerate() {
                    let (l, c, r) = (edges[m], edges[m + 1], edges[m + 2]);
                    let mut s = 0f32;
                    for i in ((l / bin_hz).ceil() as usize)..=((r / bin_hz).floor() as usize).min(N / 2) {
                        let f = i as f64 * bin_hz;
                        let w = if f <= c { (f - l) / (c - l) } else { (r - f) / (r - c) };
                        s += w.max(0.0) as f32 * (re[i] * re[i] + im[i] * im[i]);
                    }
                    *band += s;
                }
                heard += 1;
            }
            let logs: Vec<f32> = bands.iter().map(|v| (v / heard.max(1) as f32 + 1e-10).ln()).collect();
            let mut c = [0f32; MFCC];
            for (k, o) in c.iter_mut().enumerate() {
                let q = (k + 1) as f32;
                *o = logs
                    .iter()
                    .enumerate()
                    .map(|(m, v)| v * (std::f32::consts::PI * q * (m as f32 + 0.5) / BANDS as f32).cos())
                    .sum();
            }
            c
        })
        .collect();
    for k in 0..MFCC {
        let (m, sd) = {
            let n = out.len().max(1) as f32;
            let m = out.iter().map(|c| c[k]).sum::<f32>() / n;
            (m, (out.iter().map(|c| (c[k] - m).powi(2)).sum::<f32>() / n).sqrt().max(1e-4))
        };
        for c in &mut out {
            c[k] = (c[k] - m) / sd;
        }
    }
    out
}

/// A loaded song's form: its aura's bars with chroma from its sound and its lyrics, kept in the app's data.
/// What a song's form is read from besides its aura.
#[derive(Clone, Copy, Default)]
pub struct Sources<'a> {
    /// Its decoded frames and rate, when on hand: the chroma is heard from them.
    pub sound: Option<(&'a [[f32; 2]], u32)>,
    /// Else the chroma read before.
    pub chroma: &'a [[u8; 12]],
    /// Each stem's level (drums, bass, other, vocals), `djsugar_engine::vocals::RATE` a second.
    pub stems: Option<&'a [[u8; 4]]>,
    /// Its length in frames.
    pub length: usize,
}

/// Each bar's mean of each stem's level, brought to the song's loudest bar of that stem.
fn stem_bars(levels: &[[u8; 4]], rate: f64, first: f64, bar: f64, bars: usize) -> Vec<[f32; 4]> {
    let mut out: Vec<[f32; 4]> = (0..bars)
        .map(|b| {
            let a = ((first + b as f64 * bar) * rate) as usize;
            let e = ((first + (b + 1) as f64 * bar) * rate) as usize;
            let span = levels.get(a..e.min(levels.len())).unwrap_or_default();
            let n = span.len().max(1) as f32;
            let mut m = [0f32; 4];
            for l in span {
                for (k, v) in m.iter_mut().enumerate() {
                    *v += f32::from(l[k]) / n;
                }
            }
            m
        })
        .collect();
    for k in 0..4 {
        let top = out.iter().map(|m| m[k]).fold(0.0, f32::max).max(1e-3);
        for m in &mut out {
            m[k] /= top;
        }
    }
    out
}

/// A loaded song's form: its aura's bars with chroma, stem levels and lyrics, kept in the app's data.
pub fn of_song(song: Option<&Path>, a: &super::Aura, from: Sources, lyric: &Lyric) -> Structure {
    let mut bars = bars_from_aura(a);
    let tones: Vec<[u8; 12]> = match from.sound.filter(|s| !s.0.is_empty()) {
        Some((frames, rate)) => chroma(frames, rate, a.first, a.bar, bars.len())
            .into_iter()
            .map(|c| c.map(|v| (v * 255.0).round() as u8))
            .collect(),
        None => from.chroma.to_vec(),
    };
    for (b, c) in bars.iter_mut().zip(&tones) {
        b.chroma = Some(c.map(|v| f32::from(v) / 255.0));
    }
    if let Some((frames, rate)) = from.sound.filter(|s| !s.0.is_empty()) {
        for (b, t) in bars.iter_mut().zip(mfcc(frames, rate, a.first, a.bar, a.bars.len())) {
            b.timbre = Some(t);
        }
    }
    if let Some(levels) = from.stems.filter(|l| !l.is_empty()) {
        for (b, m) in bars.iter_mut().zip(stem_bars(levels, djsugar_engine::vocals::RATE, a.first, a.bar, a.bars.len()))
        {
            b.stems = Some(m);
            b.vocal = b.vocal.max(m[3]);
        }
    }
    let lines: Vec<(f64, f64, &str)> = lyric.lines.iter().map(|l| (l.0, l.1, &*l.2)).collect();
    let input = Input { bar: a.bar, first: a.first, bars, words: &lyric.words, lines: &lines };
    let mut s = kept(song, from.length, from.stems.is_some(), &input);
    if s.chroma.is_empty() {
        s.chroma = tones;
    }
    s
}

/// Bars from Flow's aura, where nothing richer is at hand.
pub fn bars_from_aura(a: &super::Aura) -> Vec<BarIn> {
    a.bars
        .iter()
        .map(|b| BarIn {
            level: b.energy,
            bands: [b.bass, (1.0 - b.bass - b.bright).max(0.0), b.bright],
            stems: None,
            chroma: None,
            onsets: b.energy * 0.5,
            vocal: b.vocal,
            timbre: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(level: f32, drums: f32, vocal: f32) -> BarIn {
        BarIn {
            level,
            bands: [drums, 0.4, 0.3],
            stems: Some([drums, 0.5, vocal, 0.4]),
            chroma: None,
            onsets: drums,
            vocal,
            timbre: None,
        }
    }

    #[test]
    fn settles_on_first_read() {
        let sec = |from, to, label| Section {
            from,
            to,
            label,
            confidence: 0.5,
            group: 0,
            energy: 0.5,
            vocal: 0.0,
            edge: None,
            lines: (0, 0),
        };
        let was = Structure {
            bar: 2.0,
            first: 0.0,
            sections: vec![sec(0, 8, Label::Intro), sec(8, 24, Label::Drop), sec(24, 32, Label::Outro)],
            ..Default::default()
        };
        let now = Structure {
            bar: 2.0,
            first: 0.5,
            sections: vec![sec(0, 12, Label::Verse), sec(12, 31, Label::Break)],
            ..Default::default()
        };
        let s = settled(&was, now);
        let got: Vec<_> = s.sections.iter().map(|x| (x.from, x.to, x.label)).collect();
        assert_eq!(got, [(0, 8, Label::Intro), (8, 24, Label::Drop), (24, 31, Label::Outro)]);
    }

    #[test]
    fn pop_form() {
        let mut bars = Vec::new();
        bars.extend((0..8).map(|_| bar(0.3, 0.8, 0.0)));
        for _ in 0..3 {
            bars.extend((0..8).map(|_| bar(0.6, 0.6, 0.5)));
            bars.extend((0..8).map(|_| bar(1.0, 0.9, 0.9)));
        }
        bars.extend((0..8).map(|_| bar(0.3, 0.1, 0.0)));
        let s = read(&Input { bar: 2.0, first: 0.0, bars, ..Default::default() }, None);
        assert_eq!(s.sections[0].label, Label::Intro);
        assert_eq!(s.sections[0].edge, Some(Edge::Beat));
        assert!(s.sections.iter().any(|x| x.label == Label::Chorus));
        assert!(!s.loops.is_empty());
        assert_eq!(from_json(&to_json(&s)), Some(s));
    }
}
