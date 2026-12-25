//! Flow, the player's DJ: each song's aura read from its analysis, a plan for every pair of songs, and the
//! mixer's moves through that plan bar by bar. Pure: the state runs the plan on the decks.

pub mod feedback;
pub mod meta;
pub mod pads;
pub mod perceive;
pub mod sequence;

use djsugar_engine::phrases::{Phrase, PhraseKind};
use sugar_analysis::{Grid, Key};

#[allow(dead_code, reason = "the policy reads it next")]
mod lyrics;

/// What the player's chip and the settings call this mode; one place so it can be renamed.
pub const NAME: &str = "Flow";
/// How much it shows off, 0 plain to 1 bold: weighs the bolder plans up and the chance taken on them.
pub const BOLDNESS: f32 = 0.65;
/// The most either song's tempo is bent, as a fraction.
pub const TEMPO_CAP: f64 = 0.08;
/// Bars over which a bent tempo is eased back after the mix.
pub const EASE_BARS: f64 = 16.0;
/// Bars over which a step on the mixer (a bass swap, a stem in) is ramped.
const STEP: f64 = 0.25;

/// How a song starts or ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Drums and bass with little else: the easiest to mix.
    Beat,
    /// Quiet, no bass: pads, noise, a fade.
    Ambient,
    /// Singing from the first or to the last bar.
    Vocal,
    /// Ends at full level, or starts on a hit.
    Cold,
}

/// One bar of a song, each 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bar {
    pub energy: f32,
    pub bass: f32,
    pub bright: f32,
    /// How likely singing is heard in it.
    pub vocal: f32,
}

/// A song as the DJ hears it: tempo, key, its parts and their weight, and how it starts and ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Aura {
    pub bpm: f64,
    /// Has a beat grid: without one it is never mixed on the beat.
    pub grid: bool,
    /// How steady the beat is on the grid, 0 to 1.
    pub confidence: f32,
    pub key: Option<Key>,
    /// Seconds of a bar and where the first starts.
    pub bar: f64,
    pub first: f64,
    pub length: f64,
    pub bars: Vec<Bar>,
    pub phrases: Vec<Phrase>,
    pub lufs: Option<f32>,
    pub intro: Edge,
    pub outro: Edge,
    pub genre: Option<String>,
    /// Plays from stems, so voices and drums can be taken apart.
    pub stems: bool,
}

/// What an aura is read from: the deck's waveform (`detail`: level, low, mid and high per `per` frames), its
/// grid, key, phrases and loudness, all kept with the song's analysis.
pub struct Facts<'a> {
    pub detail: &'a [[u8; 4]],
    pub per: usize,
    /// None for a song without a beat grid: its bars are then two seconds long and not mixed on the beat.
    pub grid: Option<Grid>,
    pub rate: u32,
    pub frames: usize,
    pub key: Option<Key>,
    pub phrases: &'a [Phrase],
    pub lufs: Option<f32>,
    pub genre: Option<&'a str>,
    pub stems: bool,
    /// The vocal stem's share of the song (0 to 255), `vocal_rate` a second, when it was separated.
    pub vocals: Option<&'a [u8]>,
    pub vocal_rate: f64,
}

/// The nominal grid of a song without one.
const NO_GRID: Grid = Grid { bpm: 120.0, first_beat: 0.0 };

/// The song's aura. Cheap: one pass over the waveform.
pub fn aura(f: &Facts) -> Aura {
    let grid = f.grid.unwrap_or(NO_GRID);
    let beat = grid.beat_frames(f.rate);
    let bar = beat * 4.0;
    let per = f.per.max(1) as f64;
    let slice = |at: f64| f.detail.get((at / per) as usize).copied().unwrap_or_default();
    let mut bars = Vec::new();
    let (mut on, mut off) = (0f32, 0f32);
    let mut at = grid.first_beat.rem_euclid(bar.max(1.0));
    while bar > per && at + bar <= f.detail.len() as f64 * per {
        let (i, j) = ((at / per) as usize, ((at + bar) / per) as usize);
        let mut sum = [0f32; 4];
        for s in &f.detail[i..j] {
            for (k, v) in sum.iter_mut().enumerate() {
                *v += f32::from(s[k]) / 255.0;
            }
        }
        let n = (j - i).max(1) as f32;
        let [level, low, mid, high] = sum.map(|v| v / n);
        let all = (low + mid + high).max(1e-4);
        bars.push(Bar { energy: level, bass: low / all, bright: high / all, vocal: mid / all });
        for b in 0..4 {
            let t = at + f64::from(b) * beat;
            on += f32::from(slice(t)[1]);
            off += f32::from(slice(t + beat * 0.5)[1]);
        }
        at += bar;
    }
    // Singing: the mid band's share well above its usual share in the song, where the song is not quiet.
    let mut shares: Vec<f32> = bars.iter().map(|b| b.vocal).collect();
    shares.sort_by(f32::total_cmp);
    let low_share = shares.get(shares.len() / 4).copied().unwrap_or(0.0);
    let loud = bars.iter().map(|b| b.energy).fold(0.0, f32::max).max(1e-4);
    for b in &mut bars {
        b.vocal = if b.energy < loud * 0.25 { 0.0 } else { ((b.vocal - low_share) * 6.0).clamp(0.0, 1.0) };
        b.energy /= loud;
    }
    let rate = f64::from(f.rate);
    // Heard from the vocal stem when there is one: its loudest share over the bar.
    if let Some(v) = f.vocals.filter(|v| !v.is_empty() && f.vocal_rate > 0.0) {
        let first = grid.first_beat.rem_euclid(bar.max(1.0));
        for (n, b) in bars.iter_mut().enumerate() {
            let from = (first + n as f64 * bar) / rate * f.vocal_rate;
            let to = from + bar / rate * f.vocal_rate;
            let span = v.get(from as usize..(to as usize).min(v.len())).unwrap_or_default();
            let sung = span.iter().filter(|&&x| x > 96).count() as f32 / span.len().max(1) as f32;
            b.vocal = (sung * 2.0).min(1.0);
        }
    }
    let confidence = match f.grid {
        Some(_) if on > 0.0 => ((on - off) / on * 2.0).clamp(0.0, 1.0),
        _ => 0.0,
    };
    Aura {
        bpm: grid.bpm,
        grid: f.grid.is_some(),
        confidence,
        key: f.key,
        bar: bar / rate,
        first: grid.first_beat.rem_euclid(bar.max(1.0)) / rate,
        length: f.frames as f64 / rate,
        intro: edge(bars.iter().take(4), false),
        outro: edge(bars.iter().rev().take(4), true),
        bars,
        phrases: f.phrases.to_vec(),
        lufs: f.lufs,
        genre: f.genre.map(str::to_lowercase),
        stems: f.stems,
    }
}

/// How the first or last four bars sound.
fn edge<'a>(bars: impl Iterator<Item = &'a Bar>, end: bool) -> Edge {
    let bars: Vec<&Bar> = bars.collect();
    let Some(outer) = bars.first() else { return Edge::Ambient };
    let n = bars.len() as f32;
    let mean = |f: fn(&Bar) -> f32| bars.iter().copied().map(f).sum::<f32>() / n;
    if outer.energy > 0.7 && (end || outer.bass > 0.3) {
        return Edge::Cold;
    }
    if mean(|b| b.vocal) > 0.5 {
        Edge::Vocal
    } else if mean(|b| b.energy) < 0.3 || mean(|b| b.bass) < 0.2 {
        Edge::Ambient
    } else {
        Edge::Beat
    }
}

impl Aura {
    /// How bright the song sounds on the whole, 0 to 1.
    fn brightness(&self) -> f32 {
        self.bars.iter().map(|b| b.bright).sum::<f32>() / self.bars.len().max(1) as f32
    }

    /// How much singing is heard over `bars` bars from `secs`, 0 to 1, and how many bars of it.
    pub fn vocals(&self, secs: f64, bars: f64) -> (f32, usize) {
        let from = ((secs - self.first) / self.bar).floor().max(0.0) as usize;
        let span = self.bars.iter().skip(from).take(bars.max(1.0) as usize);
        let sung = span.clone().filter(|b| b.vocal > 0.5).count();
        (span.map(|b| b.vocal).fold(0.0, f32::max), sung)
    }

    /// The song's peak energy over its phrases, 0 to 1.
    fn peak(&self) -> f32 {
        self.bars.iter().map(|b| b.energy).fold(0.0, f32::max)
    }

    fn mean_energy(&self) -> f32 {
        self.bars.iter().map(|b| b.energy).sum::<f32>() / self.bars.len().max(1) as f32
    }

    /// A start of a phrase of `kind`, the first or the last.
    fn phrase(&self, kind: PhraseKind, last: bool) -> Option<&Phrase> {
        let mut it = self.phrases.iter().filter(|p| p.kind == kind);
        if last { it.next_back() } else { it.next() }
    }

    /// Where the phrase starting at `start` ends.
    fn phrase_end(&self, start: f64) -> f64 {
        self.phrases.iter().map(|p| p.start).find(|&s| s > start + 1e-3).unwrap_or(self.length)
    }
}

/// The ways a song is mixed into the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Drums and bass of the next first, then its melody; the basses swap on a phrase.
    LongBlend,
    /// The next's vocals over the first's instrumental.
    VocalHandoff,
    /// The first goes out through a rising filter and echo: for a big jump in tempo or style.
    FilterExit,
    /// A clean bar of the first looped under the next, when the first's outro is weak.
    LoopBridge,
    /// A hard switch on a downbeat into the next's drop.
    DropCut,
    /// The first's tail rings out on an echo, for a cold end.
    EchoOut,
    /// A smooth crossfade shaped by the songs' energy, for songs without a beat grid.
    Fade,
}

impl Kind {
    const ALL: [Self; 7] = [
        Self::LongBlend,
        Self::VocalHandoff,
        Self::FilterExit,
        Self::LoopBridge,
        Self::DropCut,
        Self::EchoOut,
        Self::Fade,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::LongBlend => "long blend",
            Self::VocalHandoff => "vocal hand-off",
            Self::FilterExit => "filter exit",
            Self::LoopBridge => "loop bridge",
            Self::DropCut => "drop cut",
            Self::EchoOut => "echo out",
            Self::Fade => "smooth fade",
        }
    }

    /// The plans that lean on an effect rather than the EQ.
    fn bold(self) -> bool {
        matches!(self, Self::FilterExit | Self::LoopBridge | Self::DropCut | Self::EchoOut)
    }

    /// Plans where only one side's drums and effects are heard together, so keys never clash.
    fn drums_only(self) -> bool {
        matches!(self, Self::FilterExit | Self::DropCut | Self::EchoOut)
    }

    /// Plans that need no beat grid.
    fn free(self) -> bool {
        matches!(self, Self::FilterExit | Self::Fade)
    }
}

/// A mix of one song into the next. Times in each song's own seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub kind: Kind,
    /// Where the first song's window starts and the next song starts playing.
    pub out_at: f64,
    pub in_at: f64,
    /// Bars the window runs, and the bar the basses swap on.
    pub bars: f64,
    pub swap: f64,
    /// Tempo bend of each deck during the window, as fractions; the next's is eased back afterwards.
    pub rate: [f64; 2],
    /// Semitones the next song is moved during the window, for keys that clash.
    pub shift: i8,
    /// The bar of the first song looped, in its seconds.
    pub looped: Option<(f64, f64)>,
    /// Two vocals are heard together, only when both are short and the keys agree.
    pub double_vocal: bool,
    /// Stems are used rather than EQ to take voices and drums apart.
    pub stems: bool,
}

/// The pair's bpm gap, folding half and double time, as a fraction of the first's.
fn gap(a: f64, b: f64) -> f64 {
    if a <= 0.0 || b <= 0.0 {
        return 1.0;
    }
    [b, b * 2.0, b * 0.5].iter().map(|&x| x / a - 1.0).fold(f64::MAX, |m, g| if g.abs() < m.abs() { g } else { m })
}

/// Seeded steps for a pair's choices: the same pair plans the same way.
pub fn seed(a: &str, b: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for byte in a.bytes().chain([0]).chain(b.bytes()) {
        h = (h ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    h | 1
}

fn next(seed: &mut u64) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 40) as f32 / (1u64 << 24) as f32
}

/// How well each plan suits the pair, before chance and variety.
fn scores(a: &Aura, b: &Aura) -> [f32; 7] {
    let jump = gap(a.bpm, b.bpm).abs() > TEMPO_CAP || (a.genre.is_some() && b.genre.is_some() && a.genre != b.genre);
    // Atmosphere: a dark song into a bright one, or the other way, leans on the filter.
    let apart = (a.brightness() - b.brightness()).abs() > 0.2;
    let weak = a.outro != Edge::Beat;
    let clean_beat = a.confidence > 0.4 && b.confidence > 0.4;
    let hot = a.mean_energy() > 0.55 && b.peak() > 0.8 && b.phrase(PhraseKind::Drop, false).is_some();
    let b_sings = b.intro == Edge::Vocal || b.vocals(b.first, 8.0).1 > 2;
    let a_sings = a.outro == Edge::Vocal;
    let beatless = !a.grid || !b.grid;
    Kind::ALL.map(|k| match k {
        _ if beatless && !k.free() => -1.0,
        Kind::Fade if beatless => 0.8,
        Kind::Fade => -0.8,
        _ if jump && !matches!(k, Kind::FilterExit | Kind::EchoOut) => -1.0,
        Kind::FilterExit => 0.25 + if jump { 1.0 } else { 0.0 } + if apart { 0.3 } else { 0.0 },
        Kind::EchoOut => 0.2 + if a.outro == Edge::Cold { 0.8 } else { 0.0 } + if jump { 0.6 } else { 0.0 },
        Kind::LoopBridge if weak && clean_beat => 0.9,
        Kind::LoopBridge => 0.1,
        Kind::DropCut if hot && clean_beat => 0.75,
        Kind::DropCut => -0.5,
        Kind::VocalHandoff if b_sings && (a.stems || !a_sings) => 0.8,
        Kind::VocalHandoff => 0.15,
        Kind::LongBlend if !weak && b.intro == Edge::Beat => 0.85,
        Kind::LongBlend => 0.45,
    })
}

/// The plan for mixing `a` into `b`. `last` is the kind of the mix before, never chosen twice in a row.
pub fn plan(a: &Aura, b: &Aura, last: Option<Kind>, mut seed: u64) -> Plan {
    let mut s = scores(a, b);
    for (k, v) in Kind::ALL.iter().zip(s.iter_mut()) {
        *v += next(&mut seed) * 0.3 * BOLDNESS + if k.bold() { 0.15 * BOLDNESS } else { 0.0 };
        if Some(*k) == last {
            *v -= 2.0;
        }
    }
    let best = (0..s.len()).max_by(|&x, &y| s[x].total_cmp(&s[y])).unwrap_or(0);
    shape(a, b, Kind::ALL[best], &mut seed)
}

/// A short plan for a song tapped or skipped to, from `at` seconds into `a`: on its next downbeat, a drop cut,
/// an echo out or a 4 to 8 bar blend; a short fade or filter for songs without a grid.
pub fn quick(a: &Aura, b: &Aura, at: f64, last: Option<Kind>, mut seed: u64) -> Plan {
    let choices: &[Kind] = if a.grid && b.grid {
        &[Kind::DropCut, Kind::EchoOut, Kind::LongBlend]
    } else {
        &[Kind::Fade, Kind::FilterExit]
    };
    let pick = (next(&mut seed) * choices.len() as f32) as usize % choices.len();
    let mut kind = choices[pick];
    if Some(kind) == last {
        kind = choices[(pick + 1) % choices.len()];
    }
    let mut p = shape(a, b, kind, &mut seed);
    let downbeat = if a.grid { a.first + ((at - a.first) / a.bar).ceil().max(0.0) * a.bar } else { at };
    let bars = match kind {
        Kind::LongBlend => (4.0 + (next(&mut seed) * 2.0).floor() * 4.0).min(8.0),
        Kind::DropCut => 2.0,
        _ => 4.0,
    };
    p.out_at = downbeat;
    p.bars = f64::from(bars).min(((a.length - downbeat) / a.bar).floor()).max(1.0);
    p.in_at = if kind == Kind::DropCut { p.in_at.max(0.0) } else { b.first };
    p.swap = match kind {
        Kind::DropCut => p.bars,
        _ => (p.bars * 0.5).round(),
    };
    p.looped = None;
    p
}

/// The window, points, tempo and key of a mix of `kind`.
fn shape(a: &Aura, b: &Aura, kind: Kind, seed: &mut u64) -> Plan {
    let bars = match kind {
        // Long when both are calm, short when the first goes out loud.
        Kind::Fade => {
            if a.bars.iter().rev().take(4).any(|b| b.energy > 0.6) {
                4.0
            } else {
                8.0
            }
        }
        Kind::LongBlend => {
            if next(seed) < BOLDNESS {
                32.0
            } else {
                16.0
            }
        }
        Kind::VocalHandoff => 16.0,
        Kind::LoopBridge => 16.0,
        Kind::FilterExit | Kind::EchoOut => 8.0,
        Kind::DropCut => 4.0,
    };
    let room = |at: f64| ((a.length - at) / a.bar.max(1e-3)).floor();
    // Out: the outro, or the end of the last chorus or drop, on a phrase line with room for the window.
    let outro = a.phrase(PhraseKind::Outro, true).map(|p| p.start);
    let main = [PhraseKind::Chorus, PhraseKind::Drop]
        .iter()
        .filter_map(|&k| a.phrase(k, true))
        .map(|p| a.phrase_end(p.start))
        .reduce(f64::max);
    let fallback = a.length - bars * a.bar;
    let out_at = match kind {
        Kind::DropCut | Kind::LoopBridge => main.or(outro),
        _ => outro.or(main),
    }
    .filter(|&at| room(at) >= bars.min(8.0))
    .unwrap_or(fallback)
    .max(0.0);
    let bars = bars.min(room(out_at)).max(1.0);
    // In: the first drop for a cut, else the intro's start where the sound begins.
    let in_at = match kind {
        Kind::DropCut => b.phrase(PhraseKind::Drop, false).map_or(b.first, |p| p.start) - bars * b.bar,
        _ => b.first,
    }
    .max(0.0);
    let looped = (kind == Kind::LoopBridge).then_some({
        let clean = out_at - a.bar;
        (clean, clean + a.bar)
    });
    let g = gap(a.bpm, b.bpm);
    let rate = if g.abs() > TEMPO_CAP || kind.free() || !a.grid || !b.grid {
        [0.0, 0.0]
    } else if g.abs() > 0.04 {
        // Meet in the middle: each moves half way.
        let mid = g * 0.5;
        [mid, (1.0 + mid) / (1.0 + g) - 1.0]
    } else {
        [0.0, 1.0 / (1.0 + g) - 1.0]
    };
    let compatible = crate::automix::key_steps(a.key, b.key) <= 1.0 || a.key.is_none() || b.key.is_none();
    let shift = if compatible || kind.drums_only() || kind.free() || (a.stems && b.stems) {
        0
    } else {
        shift_for(a.key, b.key)
    };
    let (a_v, a_n) = a.vocals(out_at, bars);
    let (b_v, b_n) = b.vocals(in_at, bars);
    let double_vocal = a_v > 0.5 && b_v > 0.5 && a_n <= 2 && b_n <= 2 && (compatible || shift != 0);
    let swap = match kind {
        Kind::DropCut => bars,
        Kind::FilterExit | Kind::EchoOut | Kind::Fade => (bars * 0.5).round(),
        _ => (bars * 0.5 / 4.0).round() * 4.0,
    }
    .min(bars);
    Plan { kind, out_at, in_at, bars, swap, rate, shift, looped, double_vocal, stems: a.stems && b.stems }
}

/// The smallest move of `b`, at most two semitones, that brings it in key with `a`; 0 when none does.
fn shift_for(a: Option<Key>, b: Option<Key>) -> i8 {
    let Some(b) = b else { return 0 };
    [1i8, -1, 2, -2]
        .into_iter()
        .find(|&s| {
            let k = Key { tonic: (i16::from(b.tonic) + i16::from(s)).rem_euclid(12) as u8, minor: b.minor };
            crate::automix::key_steps(a, Some(k)) <= 1.0
        })
        .unwrap_or(0)
}

/// A plan under way: the decks it runs on, where the next song's window starts and a bar of it, in its frames,
/// and what was last sent so only changes are.
#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub plan: Plan,
    pub from: usize,
    pub to: usize,
    pub start: f64,
    pub bar: f64,
    /// Bars into the window at the last tick, to tell a seek from play.
    pub at: f64,
    pub sent: Option<Moves>,
}

impl Run {
    /// Bars into the window at the next song's position.
    pub fn bars_at(&self, pos: f64) -> f64 {
        (pos - self.start) / self.bar.max(1.0)
    }

    /// Whether the mix and the easing back after it are over.
    pub fn over(&self, pos: f64) -> bool {
        self.bars_at(pos) >= self.plan.bars + EASE_BARS
    }
}

/// What the mixer does `bar` bars into the window; past its end only the tempo and key ease back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moves {
    /// 0 the first song alone, 1 the next alone.
    pub fade: f32,
    /// Low, mid and high gains per deck (first, next), 1 as left.
    pub eq: [[f32; 3]; 2],
    /// The first song's filter, -1 low-pass, 0 open, 1 high-pass.
    pub filter: f32,
    /// The first song's echo send, 0 to 1.
    pub echo: f32,
    /// Stem levels per deck, 0 to 1: drums, bass, the rest, vocals.
    pub stems: [[f32; 4]; 2],
    pub rate: [f64; 2],
    pub shift: i8,
    pub looping: bool,
}

/// 0 before `from`, 1 after `to`, smooth between.
fn ramp(x: f64, from: f64, to: f64) -> f32 {
    if to <= from {
        return if x >= from { 1.0 } else { 0.0 };
    }
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    (t * t * (3.0 - 2.0 * t)) as f32
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn moves(p: &Plan, bar: f64) -> Moves {
    let n = p.bars;
    let swap = ramp(bar, p.swap - STEP, p.swap);
    let mut m = Moves {
        fade: 0.0,
        eq: [[1.0; 3]; 2],
        filter: 0.0,
        echo: 0.0,
        stems: [[1.0; 4]; 2],
        rate: p.rate,
        shift: p.shift,
        looping: false,
    };
    match p.kind {
        Kind::LongBlend | Kind::LoopBridge => {
            m.fade = mix(ramp(bar, 0.0, n * 0.25) * 0.5, 1.0, ramp(bar, n * 0.75, n));
            m.eq[1] = [swap, mix(0.3, 1.0, ramp(bar, 0.0, n * 0.5)), mix(0.5, 1.0, ramp(bar, 0.0, n * 0.25))];
            m.eq[0][0] = 1.0 - swap;
            m.eq[0][2] = mix(1.0, 0.5, ramp(bar, p.swap, n));
            if p.stems {
                // Drums first, then the rest, the bass on the swap, the voice once the first's is gone.
                m.stems[1] = [1.0, swap, ramp(bar, n * 0.125, n * 0.375), ramp(bar, p.swap, p.swap + 2.0)];
                m.stems[0][3] = 1.0 - ramp(bar, p.swap - 2.0, p.swap);
            }
            if p.kind == Kind::LoopBridge {
                m.looping = bar < n;
                m.filter = ramp(bar, p.swap, n) * 0.5;
            }
        }
        Kind::VocalHandoff => {
            m.fade = mix(ramp(bar, 0.0, 2.0) * 0.5, 1.0, ramp(bar, n * 0.75, n));
            if p.stems {
                m.stems[0][3] = 1.0 - ramp(bar, 0.0, 2.0);
            } else {
                m.eq[0][1] = mix(1.0, 0.35, ramp(bar, 0.0, 2.0));
            }
            m.eq[1][0] = swap;
            m.eq[0][0] = 1.0 - swap;
        }
        Kind::FilterExit => {
            m.filter = ramp(bar, 0.0, n) * 0.85;
            m.echo = ramp(bar, n - 2.0, n) * 0.6;
            m.fade = ramp(bar, n * 0.6, n);
            m.eq[1][0] = ramp(bar, n - 1.0, n);
        }
        Kind::DropCut => {
            m.filter = ramp(bar, 0.0, n - 0.25) * 0.6;
            m.echo = ramp(bar, n - 0.5, n - 0.25) * 0.5;
            m.fade = if bar >= n { 1.0 } else { 0.0 };
        }
        Kind::Fade => {
            // Equal power, so the middle does not dip; the first's highs soften on the way out.
            let t = f64::from(ramp(bar, 0.0, n));
            m.fade = (t * std::f64::consts::FRAC_PI_2).sin().powi(2) as f32;
            m.eq[0][2] = mix(1.0, 0.6, t as f32);
        }
        Kind::EchoOut => {
            m.echo = ramp(bar, 0.0, 2.0) * 0.75;
            m.fade = ramp(bar, 2.0, n);
            m.eq[0][0] = 1.0 - ramp(bar, 1.0, 2.0);
        }
    }
    if !p.double_vocal && !p.stems && p.kind != Kind::VocalHandoff && bar < p.swap {
        m.eq[1][1] = m.eq[1][1].min(0.5);
    }
    // Past the window the next song's tempo and key come home.
    let home = ramp(bar, n, n + EASE_BARS);
    m.rate[1] = p.rate[1] * f64::from(1.0 - home);
    if bar >= n + EASE_BARS * 0.5 {
        m.shift = 0;
    }
    m
}

/// The plan in one line for the log.
pub fn describe(p: &Plan, a: (&str, f64), b: (&str, f64), loud: (Option<f32>, Option<f32>)) -> String {
    let time = |s: f64| format!("{}:{:02}", (s / 60.0) as u32, (s % 60.0) as u32);
    let mut line = format!(
        "flow: \"{}\" -> \"{}\": {} over {} bars at A {} / B {}",
        a.0,
        b.0,
        p.kind.name(),
        p.bars,
        time(p.out_at),
        time(p.in_at)
    );
    if matches!(p.kind, Kind::LongBlend | Kind::VocalHandoff | Kind::LoopBridge) {
        line += &format!(", bass swap at bar {}", p.swap + 1.0);
    }
    if p.rate != [0.0, 0.0] {
        let (ta, tb) = (a.1 * (1.0 + p.rate[0]), b.1 * (1.0 + p.rate[1]));
        line += &format!(", tempo {ta:.0}->{tb:.0} eased back over {EASE_BARS} bars");
    }
    if p.shift != 0 {
        line += &format!(", key {:+} st", p.shift);
    }
    if p.stems {
        line += ", stems";
    }
    if let (Some(x), Some(y)) = loud {
        line += &format!(", loudness {x:.0}->{y:.0} LUFS");
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(bpm: f64, intro: Edge, outro: Edge, vocal: f32) -> Aura {
        let bars = (0..96)
            .map(|i| Bar { energy: if (16..80).contains(&i) { 0.9 } else { 0.5 }, bass: 0.4, bright: 0.2, vocal })
            .collect();
        let p = |bar: f64, kind| Phrase { start: bar * 2.0, kind, energy: 0 };
        Aura {
            bpm,
            confidence: 0.8,
            key: Some(Key { tonic: 0, minor: true }),
            bar: 2.0,
            first: 0.0,
            length: 192.0,
            bars,
            phrases: vec![
                p(0.0, PhraseKind::Intro),
                p(16.0, PhraseKind::Drop),
                p(48.0, PhraseKind::Chorus),
                p(80.0, PhraseKind::Outro),
            ],
            lufs: Some(-9.0),
            intro,
            outro,
            genre: None,
            stems: false,
            grid: true,
        }
    }

    #[test]
    fn a_big_tempo_jump_goes_out_through_the_filter_or_echo() {
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(90.0, Edge::Beat, Edge::Beat, 0.0));
        for s in 1..40 {
            let p = plan(&a, &b, None, s);
            assert!(matches!(p.kind, Kind::FilterExit | Kind::EchoOut), "{p:?}");
            assert_eq!(p.rate, [0.0, 0.0], "no tempo bent past the cap");
        }
        assert_eq!(plan(&a, &b, Some(Kind::EchoOut), 7).kind, Kind::FilterExit);
    }

    #[test]
    fn two_singing_songs_never_sing_over_each_other() {
        let (a, b) = (song(124.0, Edge::Vocal, Edge::Vocal, 0.9), song(125.0, Edge::Vocal, Edge::Vocal, 0.9));
        for s in 1..40 {
            let p = plan(&a, &b, None, s);
            assert!(!p.double_vocal, "{p:?}");
            let m = moves(&p, 3.0);
            let both = m.fade > 0.05 && m.fade < 0.95 && m.eq[0][1] > 0.6 && m.eq[1][1] > 0.6;
            assert!(!both || p.kind == Kind::VocalHandoff && m.eq[0][1] < 0.6, "{p:?} {m:?}");
        }
    }

    #[test]
    fn a_weak_outro_is_bridged_on_a_loop() {
        let (a, mut b) = (song(124.0, Edge::Beat, Edge::Ambient, 0.0), song(124.0, Edge::Beat, Edge::Beat, 0.0));
        b.phrases[1].kind = PhraseKind::Chorus;
        let p = plan(&a, &b, None, 3);
        assert_eq!(p.kind, Kind::LoopBridge);
        let (from, to) = p.looped.unwrap();
        assert!((to - from - a.bar).abs() < 1e-9 && to <= p.out_at + 1e-9);
        assert!(moves(&p, 2.0).looping && !moves(&p, p.bars).looping);
    }

    #[test]
    fn no_plan_twice_in_a_row_and_the_same_pair_plans_alike() {
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(126.0, Edge::Beat, Edge::Beat, 0.0));
        let mut last = None;
        for s in 1..30 {
            let p = plan(&a, &b, last, s);
            assert_ne!(Some(p.kind), last);
            assert_eq!(p, plan(&a, &b, last, s));
            last = Some(p.kind);
        }
        assert_eq!(seed("A", "B"), seed("A", "B"));
        assert_ne!(seed("A", "B"), seed("B", "A"));
    }

    #[test]
    fn mixes_start_on_phrase_lines_and_tempo_stays_in_bounds() {
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(128.0, Edge::Beat, Edge::Beat, 0.0));
        for s in 1..20 {
            let p = plan(&a, &b, None, s);
            assert!(a.phrases.iter().any(|ph| (ph.start - p.out_at).abs() < 1e-9) || p.kind == Kind::DropCut);
            assert!(p.rate.iter().all(|r| r.abs() <= TEMPO_CAP));
            if p.kind == Kind::FilterExit {
                continue;
            }
            // The two meet: the next song's tempo bent to the first's.
            let (ta, tb) = (a.bpm * (1.0 + p.rate[0]), b.bpm * (1.0 + p.rate[1]));
            assert!((ta - tb).abs() < 0.01, "{ta} {tb}");
        }
    }

    #[test]
    fn the_mixer_ramps_without_jumps_and_comes_home() {
        let a = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        let p = shape(&a, &song(126.0, Edge::Beat, Edge::Beat, 0.0), Kind::LongBlend, &mut 5);
        let mut was = moves(&p, 0.0);
        assert_eq!(was.fade, 0.0);
        assert_eq!(was.eq[1][0], 0.0, "the next song's bass waits for the swap");
        let mut bar = 0.0;
        while bar < p.bars + EASE_BARS + 1.0 {
            bar += 1.0 / 64.0;
            let m = moves(&p, bar);
            assert!((m.fade - was.fade).abs() < 0.1 && (m.eq[0][0] - was.eq[0][0]).abs() < 0.1, "at {bar}");
            was = m;
        }
        assert!((was.fade - 1.0).abs() < 1e-6);
        assert!(was.eq[1].iter().all(|g| (g - 1.0).abs() < 1e-6), "{:?}", was.eq);
        assert_eq!(was.rate[1], 0.0, "eased back to its own tempo");
        let cut = shape(&a, &a, Kind::DropCut, &mut 5);
        assert_eq!((moves(&cut, cut.bars - 0.01).fade, moves(&cut, cut.bars).fade), (0.0, 1.0));
    }

    #[test]
    fn the_aura_is_read_from_the_waveform() {
        // 120 BPM at 48 kHz: 375 slices of 256 to a bar. Pads for 8 bars, then a beat with a voice.
        let grid = Grid { bpm: 120.0, first_beat: 0.0 };
        let detail: Vec<[u8; 4]> = (0..48 * 375)
            .map(|n| {
                let (bar, in_beat) = (n / 375, ((n + 1) as f64 % 93.75) < 20.0);
                match bar {
                    0..8 => [40, 2, 30, 30],
                    8..24 => [220, if in_beat { 250 } else { 40 }, 60, 60],
                    _ => [230, if in_beat { 250 } else { 40 }, 220, 60],
                }
            })
            .collect();
        let f = Facts {
            detail: &detail,
            per: 256,
            grid: Some(grid),
            rate: 48_000,
            frames: detail.len() * 256,
            key: None,
            phrases: &[],
            lufs: None,
            genre: Some("House"),
            stems: false,
            vocals: None,
            vocal_rate: 0.0,
        };
        let au = aura(&f);
        assert_eq!(au.bars.len(), 48);
        assert_eq!(au.intro, Edge::Ambient);
        assert!(au.bars[10].vocal < 0.5 && au.bars[30].vocal > 0.5, "{:?}", &au.bars[10..31]);
        assert!(au.confidence > 0.5, "{}", au.confidence);
        assert_eq!(au.genre.as_deref(), Some("house"));
        // With the vocal stem's levels, singing is heard only where the stem has it: here bars 40 on.
        let sung: Vec<u8> = (0..96 * 10).map(|n| if n >= 80 * 10 { 200 } else { 0 }).collect();
        let au = aura(&Facts { vocals: Some(&sung), vocal_rate: 10.0, ..f });
        assert!(au.bars[30].vocal < 0.5 && au.bars[41].vocal > 0.5);
        let beatless = aura(&Facts { grid: None, vocals: None, ..f });
        assert!(!beatless.grid && beatless.confidence == 0.0 && (beatless.bar - 2.0).abs() < 1e-9);
    }

    #[test]
    fn songs_without_a_grid_fade_or_filter_never_on_the_beat() {
        let mut a = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        a.grid = false;
        let b = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        let mut last = None;
        for s in 1..20 {
            let p = plan(&a, &b, last, s);
            assert!(matches!(p.kind, Kind::Fade | Kind::FilterExit), "{p:?}");
            assert_eq!((p.rate, p.shift, p.looped), ([0.0; 2], 0, None));
            last = Some(p.kind);
        }
        let f = shape(&a, &b, Kind::Fade, &mut 3);
        let mid = moves(&f, f.bars * 0.5);
        assert!((mid.fade - 0.5).abs() < 0.01, "equal power at the middle");
    }

    #[test]
    fn a_skip_gets_a_short_mix_on_the_next_downbeat() {
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(124.0, Edge::Beat, Edge::Beat, 0.0));
        let mut last = None;
        for s in 1..20 {
            let p = quick(&a, &b, 61.3, last, s);
            assert!(matches!(p.kind, Kind::DropCut | Kind::EchoOut | Kind::LongBlend), "{p:?}");
            assert!((p.out_at - 62.0).abs() < 1e-9, "the next bar line, {}", p.out_at);
            assert!(p.bars <= 8.0 && p.looped.is_none());
            assert_ne!(Some(p.kind), last);
            last = Some(p.kind);
        }
    }

    #[test]
    fn stems_fade_rather_than_switch() {
        let mut a = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        a.stems = true;
        let p = shape(&a, &a, Kind::LongBlend, &mut 5);
        assert!(p.stems);
        let mut was = moves(&p, 0.0).stems;
        let mut bar = 0.0;
        while bar < p.bars {
            bar += 1.0 / 64.0;
            let now = moves(&p, bar).stems;
            for d in 0..2 {
                for k in 0..4 {
                    assert!((now[d][k] - was[d][k]).abs() < 0.1, "stem {k} of {d} at {bar}");
                }
            }
            was = now;
        }
        assert_eq!(was, [[1.0, 1.0, 1.0, 0.0], [1.0; 4]]);
    }
}
