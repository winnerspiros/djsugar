//! Flow, the player's DJ: each song's aura read from its analysis, a plan for every pair of songs, and the
//! mixer's moves through that plan bar by bar. Pure: the state runs the plan on the decks.

pub mod arc;
pub mod audience;
pub mod capture;
mod cmove;
pub mod compose;
pub mod craft;
pub mod critic;
pub mod cue;
pub mod embed;
pub mod feedback;
pub mod fx;
pub mod fx_rate;
pub mod greek;
pub mod history;
pub mod home;
pub mod human;
mod imitate;
pub mod journal;
pub mod lanes;
mod learned;
pub mod meta;
pub mod move_prior;
pub mod pads;
pub mod perceive;
pub mod perform;
pub mod points;
pub mod remix;
pub mod ride;
pub mod seamplan;
mod select;
pub mod sequence;
pub mod sound;
pub mod station;
pub mod structure;
pub mod taste;
mod technique;
pub mod timing;
pub mod transition_prior;
mod trees;
#[cfg(test)]
mod understand_eval;

use djsugar_engine::phrases::{Phrase, PhraseKind};
use sugar_analysis::{Grid, Key};

mod brain;
pub mod lyrics;
mod priors;

pub use brain::{BEAT_GAP, Outcome, PAD_WILD, begun, broke, holds, outcome, remix as remix_program, what_broke};

/// What the player's chip and the settings call this mode; one place so it can be renamed.
pub const NAME: &str = "Flow";
/// How much it shows off, 0 plain to 1 bold: weighs the bolder plans up and the chance taken on them.
pub const BOLDNESS: f32 = 0.65;
/// The most either song's tempo is bent, as a fraction.
pub const TEMPO_CAP: f64 = 0.08;
/// The most either song is bent in a ramped blend, eased over its first half: a pair too far apart for the cap
/// above (ORES at 173 into Katsiki at 101, 16.6% by half time) meets there instead of being cut.
pub const RAMP_CAP: f64 = 0.10;

/// The widest tempo gap a ramped blend meets, each song bent [`RAMP_CAP`] at most.
pub fn ramp_gap() -> f64 {
    (1.0 + RAMP_CAP) * (1.0 + RAMP_CAP) - 1.0
}

/// Whether a plan throws an echo anywhere: the owner hears Flow's echo as bad, and no transition plays one.
pub fn throws_echo(p: &Plan) -> bool {
    p.kind == Kind::EchoOut
        || p.fx.is_some_and(|f| fx::TABLE.get(usize::from(f.effect)).is_some_and(|i| i.family == fx::Family::Delay))
}

/// Tempo gaps past this are met half way by each song; below it B alone moves, too little to hear.
const MEET_GAP: f64 = 0.01;
/// Bars over which a bent tempo is eased back after the mix.
pub const EASE_BARS: f64 = 16.0;
/// Bars over which a step on the mixer (a bass swap, a stem in) is ramped.
const STEP: f64 = 0.25;
/// The shortest echo out, in A's bars: the echo needs two to build and B two to come up under its tail.
pub const ECHO_LEAST: f64 = 4.0;
/// The latest a fade crosses, as a share of its window, when it waits out B's quiet intro.
const FADE_MID_MOST: f64 = 0.75;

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
    /// Seconds of a bar, its beats, and where the first starts.
    pub bar: f64,
    pub meter: u8,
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
    /// The downbeats Beat This! heard, in seconds; bars may differ in length. Empty: the meter is guessed.
    pub downbeats: &'a [f64],
    /// The share of the beat tracker's own beats on the grid (0 or NaN unknown), as the engine's analysis
    /// measured it.
    pub grid_fit: f32,
}

/// Bars from the first of `downs` (seconds) to `t`, a fraction within a bar; outside the list the bars run on at
/// `nominal` seconds. Without two downbeats, bars of `nominal` from 0.
pub fn bar_index(downs: &[f64], t: f64, nominal: f64) -> f64 {
    let nominal = nominal.max(1e-3);
    if downs.len() < 2 {
        return t / nominal;
    }
    let k = downs.partition_point(|&d| d <= t);
    if k == 0 {
        (t - downs[0]) / nominal
    } else if k == downs.len() {
        (k - 1) as f64 + (t - downs[k - 1]) / nominal
    } else {
        (k - 1) as f64 + (t - downs[k - 1]) / (downs[k] - downs[k - 1]).max(1e-3)
    }
}

/// The second bar `x` (as [`bar_index`] counts) falls on.
pub fn bar_time(downs: &[f64], x: f64, nominal: f64) -> f64 {
    let nominal = nominal.max(1e-3);
    if downs.len() < 2 {
        return x * nominal;
    }
    let last = (downs.len() - 1) as f64;
    if x < 0.0 {
        downs[0] + x * nominal
    } else if x >= last {
        downs[downs.len() - 1] + (x - last) * nominal
    } else {
        let k = x.floor() as usize;
        downs[k] + (x - k as f64) * (downs[k + 1] - downs[k])
    }
}

/// The nominal grid of a song without one.
const NO_GRID: Grid = Grid { bpm: 120.0, first_beat: 0.0 };

/// The song's aura. Cheap: one pass over the waveform.
pub fn aura(f: &Facts) -> Aura {
    let grid = f.grid.unwrap_or(NO_GRID);
    let beat = grid.beat_frames(f.rate);
    let per = f.per.max(1) as f64;
    let slice = |at: f64| f.detail.get((at / per) as usize).copied().unwrap_or_default();
    // The meter from the downbeats heard (its usual bar, in beats), else from each beat's accent.
    let first_beat = grid.first_beat.rem_euclid(beat.max(1.0));
    let rate = f64::from(f.rate);
    let heard = f.grid.is_some() && f.downbeats.len() >= 4 && beat > 0.0;
    let meter = if heard {
        let mut lens: Vec<f64> = f.downbeats.windows(2).map(|w| (w[1] - w[0]) * rate / beat).collect();
        lens.sort_by(f64::total_cmp);
        let beats = lens[lens.len() / 2].round().clamp(1.0, 16.0) as u8;
        sugar_analysis::Meter { beats, downbeat: 0 }
    } else if f.grid.is_some() && beat > per {
        let n = ((f.detail.len() as f64 * per - first_beat) / beat).max(0.0) as usize;
        let accents: Vec<f32> = (0..n)
            .map(|i| {
                let s = slice(first_beat + i as f64 * beat);
                f32::from(s[0]) + f32::from(s[1])
            })
            .collect();
        sugar_analysis::meter(&accents)
    } else {
        sugar_analysis::Meter::COMMON
    };
    let bar = beat * f64::from(meter.beats);
    let downbeat = if heard {
        f.downbeats[0] * rate
    } else {
        (first_beat + meter.downbeat as f64 * beat).rem_euclid(bar.max(1.0))
    };
    // Each bar's start, in frames: the heard ones (bars of their own lengths), else even bars.
    let end = f.detail.len() as f64 * per;
    let mut starts: Vec<f64> = Vec::new();
    if heard {
        starts.extend(f.downbeats.iter().map(|s| s * rate).filter(|s| (0.0..=end).contains(s)));
    } else if bar > per {
        let mut at = downbeat;
        while at <= end {
            starts.push(at);
            at += bar;
        }
    }
    let mut bars = Vec::new();
    let (mut on, mut off) = (0f32, 0f32);
    for w in starts.windows(2) {
        let (at, next) = (w[0], w[1]);
        if next - at <= per {
            continue;
        }
        let (i, j) = ((at / per) as usize, ((next / per) as usize).min(f.detail.len()));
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
        let mut t = at;
        while t + beat * 0.5 < next {
            on += f32::from(slice(t)[1]);
            off += f32::from(slice(t + beat * 0.5)[1]);
            t += beat;
        }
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
    // Heard from the vocal stem when there is one: its loudest share over the bar.
    if let Some(v) = f.vocals.filter(|v| !v.is_empty() && f.vocal_rate > 0.0) {
        for (b, w) in bars.iter_mut().zip(starts.windows(2).filter(|w| w[1] - w[0] > per)) {
            let (from, to) = (w[0] / rate * f.vocal_rate, w[1] / rate * f.vocal_rate);
            let span = v.get(from as usize..(to as usize).min(v.len())).unwrap_or_default();
            let sung = span.iter().filter(|&&x| x > 96).count() as f32 / span.len().max(1) as f32;
            b.vocal = (sung * 2.0).min(1.0);
        }
    }
    // How surely the grid is the song's beat: the share of the tracker's own beats on it, as the engine
    // measured them. Unknown (an analysis from before), the low band's lift on the beat over the off-beat, which
    // reads a sustained bass or an off-beat bassline (laiko, hip-hop, house) as no beat at all.
    let confidence = match f.grid {
        Some(_) if f.grid_fit.is_finite() && f.grid_fit > 0.0 => f.grid_fit.clamp(0.0, 1.0),
        Some(_) if on > 0.0 => ((on - off) / on * 2.0).clamp(0.0, 1.0),
        _ => 0.0,
    };
    Aura {
        bpm: grid.bpm,
        grid: f.grid.is_some(),
        confidence,
        key: f.key,
        bar: bar / rate,
        meter: meter.beats,
        first: downbeat / rate,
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

/// A bar's level, of the song's loudest, that is heard at the song's own level: below it a fade-out or a
/// fade-in from silence. A window ending past it was mixed under A's fade-out, a hole of 15 dB.
const HEARD: f32 = 0.3;
/// A bar's level, of the loudest, above near silence: B enters no earlier than this.
const AUDIBLE: f32 = 0.12;

impl Aura {
    /// Where the song stops being heard at its own level, in seconds: the end of its last bar at [`HEARD`],
    /// before any fade-out or silence the file ends on (15 s of it after one song's end).
    pub fn heard_end(&self) -> f64 {
        // Bars read only part way (the song still decoding) say nothing of its end: it is heard to its length.
        let read = self.first + self.bars.len() as f64 * self.bar;
        if self.bar > 0.0 && read < self.length - 2.0 * self.bar {
            return self.length;
        }
        match self.bars.iter().rposition(|b| b.energy >= HEARD) {
            Some(i) if self.bar > 0.0 => (self.first + (i + 1) as f64 * self.bar).min(self.length),
            _ => self.length,
        }
    }

    /// Where the song begins to sound, in seconds: the start of its first bar above near silence.
    pub fn heard_start(&self) -> f64 {
        match self.bars.iter().position(|b| b.energy >= AUDIBLE) {
            Some(i) if self.bar > 0.0 => (self.first + i as f64 * self.bar).clamp(0.0, self.length),
            _ => 0.0,
        }
    }

    /// Where the song is first heard at its own level, in seconds: the start of its first bar at [`HEARD`]. Under
    /// it a quiet intro, which a blend must not lean on alone while the first song goes.
    pub fn loud_start(&self) -> f64 {
        match self.bars.iter().position(|b| b.energy >= HEARD) {
            Some(i) if self.bar > 0.0 => (self.first + i as f64 * self.bar).clamp(0.0, self.length),
            _ => self.heard_start(),
        }
    }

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
    /// The first goes silent for a beat or two, then the next lands on its downbeat.
    PowerCut,
    /// The first stops on a vinyl brake, the next starts as it ends.
    Brake,
    /// The first spins back, the next starts as it ends.
    Spinback,
    /// The first stripped to its drums, the next built over them, keys never heard together.
    DrumBridge,
    /// The first's last beats rolled shorter and shorter, into the next's downbeat.
    RollBuild,
}

impl Kind {
    pub const ALL: [Self; 12] = [
        Self::LongBlend,
        Self::VocalHandoff,
        Self::FilterExit,
        Self::LoopBridge,
        Self::DropCut,
        Self::EchoOut,
        Self::Fade,
        Self::PowerCut,
        Self::Brake,
        Self::Spinback,
        Self::DrumBridge,
        Self::RollBuild,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|&k| k == self).unwrap_or(0)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::LongBlend => "long blend",
            Self::VocalHandoff => "vocal hand-off",
            Self::FilterExit => "filter exit",
            Self::LoopBridge => "loop bridge",
            Self::DropCut => "drop cut",
            Self::EchoOut => "echo out",
            Self::Fade => "smooth fade",
            Self::PowerCut => "power cut",
            Self::Brake => "brake",
            Self::Spinback => "spinback",
            Self::DrumBridge => "drum bridge",
            Self::RollBuild => "roll build",
        }
    }

    /// The plans that lean on an effect rather than the EQ.
    fn bold(self) -> bool {
        !matches!(self, Self::LongBlend | Self::VocalHandoff | Self::Fade)
    }

    /// Plans where the next comes in all at once as the window ends.
    fn cut(self) -> bool {
        matches!(self, Self::DropCut | Self::PowerCut | Self::Brake | Self::Spinback | Self::RollBuild)
    }

    /// Plans where both songs are heard together as a blend, so the window is a real overlap.
    pub fn blend(self) -> bool {
        matches!(self, Self::Fade | Self::LongBlend | Self::VocalHandoff | Self::DrumBridge | Self::LoopBridge)
    }

    /// Plans where only one side's drums and effects are heard together, so keys never clash.
    fn drums_only(self) -> bool {
        matches!(
            self,
            Self::FilterExit
                | Self::DropCut
                | Self::EchoOut
                | Self::PowerCut
                | Self::Brake
                | Self::Spinback
                | Self::DrumBridge
                | Self::RollBuild
        )
    }

    /// Plans that need no beat grid.
    fn free(self) -> bool {
        matches!(self, Self::FilterExit | Self::Fade | Self::Brake | Self::Spinback)
    }
}

/// The shape of a plan's curves, chosen per mix: where the fade crosses, how far filter and echo go, how long
/// a power cut's silence, a brake or a roll lasts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    /// Fraction of the window where the next song reaches half way.
    pub fade_mid: f32,
    pub filter: f32,
    pub echo: f32,
    /// Beats of a power cut's silence, a brake's or spinback's length, or a roll's span.
    pub beats: f64,
    pub echo_fx: EchoFx,
}

impl Curve {
    pub const PRIOR: Self = Self { fade_mid: 0.5, filter: 0.85, echo: 0.6, beats: 4.0, echo_fx: EchoFx::PRIOR };
}

/// How the echo rings: its feedback across a throw and in a freeze, the tail's beats, and its delay in beats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EchoFx {
    /// Feedback at no send and at the throw's peak; a freeze's at the window's end, rising from the throw's peak.
    pub throw: [f32; 2],
    pub freeze: f32,
    /// After the window: beats for the send to fall, then for the feedback to ease to `release`, then ringing.
    pub fall: f64,
    pub ease: f64,
    pub release: f32,
    pub ring: f64,
    pub delay: f64,
}

impl EchoFx {
    pub const PRIOR: Self =
        Self { throw: [0.45, 0.75], freeze: 0.92, fall: 1.0, ease: 2.0, release: 0.4, ring: 8.0, delay: 1.0 };
    /// Feedback stays under 1, so nothing runs away.
    pub const MOST: f32 = 0.97;

    /// Beats after the send has fallen before the echo may go off: its ring, and never before the tail is
    /// 60 dB down at the release feedback.
    pub fn tail(&self) -> f64 {
        let fb = f64::from(self.release.clamp(0.01, Self::MOST));
        let repeats = (1e-3f64).ln() / fb.ln();
        self.ease + self.ring.max(repeats * self.delay.max(1.0 / 16.0))
    }
}

/// A one-shot move on the first song at a bar of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// A brake or a spinback over this many seconds.
    Brake(f32),
    Spin(f32),
    Scratch(Scratch),
}

/// A scratch the engine plays on the first song: a technique of `techniques::NAMES`, over `beats`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scratch {
    pub tech: u8,
    pub from: ScratchFrom,
    pub beats: f32,
}

/// What a scratch is played on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScratchFrom {
    /// Where the first song is.
    Here,
    /// The first song's hot cue.
    HotCue(u8),
    /// A confirmed sung word of the first song, its start and end in seconds; the voice is heard alone.
    Word(f64, f64),
}

/// What is known of the pair besides their auras: lyric indexes, catalogue tags, sound embeddings, the set
/// planner's score for the next song and the first song's hot cue (seconds).
#[derive(Clone, Copy, Debug, Default)]
pub struct Known<'a> {
    pub lyrics: [Option<&'a lyrics::Index>; 2],
    pub rarity: Option<&'a lyrics::Rarity>,
    pub tags: [&'a [meta::Tag]; 2],
    pub embedding: [Option<&'a [f32]>; 2],
    pub pick: Option<f32>,
    pub cue: Option<(u8, f64)>,
    /// Both songs' spectra, once read from their decoded sound.
    pub sound: [Option<&'a sound::Spectra>; 2],
    /// Both songs' form: sections, cues, loops and where they sing.
    pub structure: [Option<&'a structure::Structure>; 2],
    /// The first song as the pad studio's parts read it.
    pub pads: Option<pads::Song<'a>>,
    /// Both songs' audience features.
    pub crowd: [audience::Crowd; 2],
    /// Where the first song came in and where it is as the plan is made, so it plays long enough.
    pub played: timing::Played,
    /// Seconds of sound stems are made in a second while they are not yet made, 0 while that waits for heat: a
    /// stem move whose window cannot be made before A leaves plays without them.
    pub stems_pace: Option<f64>,
}

/// Up to `most` (bar, value) breakpoints of `f` from bar `from` to `to`, placed where a straight line between
/// them strays most, so steps stay sharp and long ramps take few points.
pub fn lane(f: impl Fn(f64) -> f64, from: f64, to: f64, most: usize) -> Vec<(f64, f64)> {
    const N: usize = 128;
    let mut xs = vec![from];
    // A jump between samples is found to the 2^-30 of a step, so it stays a step: sampled, B's fader crept
    // open over a 16th of the window (up to a beat), heard up to 210 ms before the instant put in phase.
    for i in 1..=N {
        let (lo, hi) = (*xs.last().unwrap_or(&from), from + (to - from) * i as f64 / N as f64);
        let (ya, yb) = (f(lo), f(hi));
        if (yb - ya).abs() > 0.05 {
            let (mut a, mut b) = (lo, hi);
            for _ in 0..30 {
                let m = 0.5 * (a + b);
                if (f(m) - ya).abs() < (f(m) - yb).abs() {
                    a = m;
                } else {
                    b = m;
                }
            }
            xs.extend([a, b].into_iter().filter(|&x| x > lo && x < hi));
        }
        xs.push(hi);
    }
    let n = xs.len() - 1;
    let ys: Vec<f64> = xs.iter().map(|&x| f(x)).collect();
    let mut keep = vec![0, n];
    while keep.len() < most.max(2) {
        let mut worst = (1e-3, None);
        for w in keep.windows(2) {
            let (i, j) = (w[0], w[1]);
            for (k, &y) in ys.iter().enumerate().take(j).skip(i + 1) {
                let t = (xs[k] - xs[i]) / (xs[j] - xs[i]).max(1e-12);
                let e = (ys[i] + (ys[j] - ys[i]) * t - y).abs();
                if e > worst.0 {
                    worst = (e, Some(k));
                }
            }
        }
        let Some(k) = worst.1 else { break };
        let at = keep.partition_point(|&x| x < k);
        keep.insert(at, k);
    }
    keep.into_iter().map(|k| (xs[k], ys[k])).collect()
}

/// The lyric moves between the pair's lyric indexes, none without both.
fn lyric_moves(k: &Known) -> Vec<lyrics::Action> {
    let [Some(x), Some(y)] = k.lyrics else { return Vec::new() };
    let found = match k.rarity {
        Some(r) => lyrics::links_with(x, y, r),
        None => lyrics::links(x, y),
    };
    lyrics::lyric_actions(x, y, &found)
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
    /// A's stem heard alone over B's last bar before a cut, by its place (0 drums, 3 vocals).
    pub ride: Option<u8>,
    pub curve: Curve,
    /// A one-shot move, at a bar of the window.
    pub trigger: Option<(f64, Act)>,
    /// A pad studio part played under the window, and the seed it was made from.
    pub pad: Option<(pads::Use, u64)>,
    /// An engine effect, an FX station scene and a rhythmic pattern played in the window, if any.
    pub fx: Option<fx::FxMove>,
    pub station: Option<fx::StationMove>,
    pub pattern: Option<fx::Pattern>,
    /// More moves layered over the window, each on a deck's grid with its own start and length.
    pub layers: compose::Layers,
    /// A loop held and sized by a lane, bars down to a buzz and back.
    pub loop_move: Option<fx::LoopMove>,
    /// The decision it came from, for learning from how it went.
    pub id: u32,
    /// Beats to a bar of each song.
    pub meter: [f64; 2],
}

/// How much longer than the pace says stems are given, for the turns and rests they wait through.
pub const STEMS_SLACK: f64 = 1.5;

/// Whether a stem move `p` has its window's stems by A's leaving, made at `pace` from `now`: each song's window
/// and a bar either side, as they are asked for.
pub fn stems_in_time(a: &Aura, b: &Aura, p: &Plan, now: f64, pace: f64) -> bool {
    let work = (p.bars + 2.0) * (a.bar + b.bar);
    pace > 0.0 && p.out_at - a.bar >= now + STEMS_SLACK * work / pace
}

/// The plan's move without stems, for songs whose stems were not made in time: no stem rides, patterns or hands.
pub fn unstemmed(p: &Plan) -> Plan {
    let mut q = Plan { stems: false, ride: None, ..*p };
    q.pattern = q.pattern.filter(|x| !matches!(x.target, fx::Target::Stem(_)));
    while !compose::fits(&q) {
        let Some(l) = q.layers.iter_mut().rev().find(|l| l.is_some()) else { break };
        *l = None;
    }
    q
}

/// A stem move whose stems were not made in time, designed again as an EQ blend: 8 or 16 bars from its point,
/// basses swapped half way, no echo or extras. A pair too far apart to beat-match keeps its move unstemmed.
pub fn eq_blend(a: &Aura, b: &Aura, p: &Plan) -> Plan {
    let q = unstemmed(p);
    // Too far apart to meet: A filtered out over the same bars, never the cut it was.
    let kind = if brain::together(a, b) { Kind::LongBlend } else { Kind::FilterExit };
    let room = ((a.heard_end() - p.out_at) / a.bar.max(1e-3)).floor();
    let bars = if p.bars >= 12.0 && room >= 16.0 { 16.0 } else { (room - room % 4.0).clamp(4.0, 8.0) };
    // A cut landed B's drop at the window's end: the blend lands it there too.
    let in_at = if p.kind.cut() { (p.in_at + (p.bars - bars) * b.bar).max(0.0) } else { p.in_at };
    let mut e = Plan {
        kind,
        in_at,
        bars,
        swap: bars * 0.5,
        looped: None,
        double_vocal: false,
        trigger: None,
        pad: None,
        fx: None,
        station: None,
        pattern: None,
        layers: [None; compose::MAX_EXTRA],
        loop_move: None,
        ..q
    };
    tempo_and_key(a, b, &mut e, true, true);
    e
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

/// The plan for mixing `a` into `b`, chosen by the scorer among many candidates. `last` is the mix before.
pub fn plan(a: &Aura, b: &Aura, last: Option<Kind>, seed: u64, known: &Known) -> Plan {
    let lyric = lyric_moves(known);
    brain::choose(a, b, &brain::Ctx { last, at: None, lyric: &lyric, known }, seed)
}

/// A short plan for a song tapped or skipped to, from `at` seconds into `a`, from its next downbeat.
pub fn quick(a: &Aura, b: &Aura, at: f64, last: Option<Kind>, seed: u64, known: &Known) -> Plan {
    brain::choose(a, b, &brain::Ctx { last, at: Some(at), lyric: &[], known }, seed)
}

/// The window, points, tempo and key of a mix of `kind`.
/// A live edit as a plan the critic hears: a cut on the downbeat `at` of song `a` into itself at `to`.
pub fn edit_plan(a: &Aura, at: f64, to: f64) -> Plan {
    let mut seed = at.to_bits() ^ to.to_bits();
    Plan { out_at: at, in_at: to, bars: 1.0, swap: 0.0, ..shape(a, a, Kind::DropCut, &mut seed) }
}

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
        Kind::VocalHandoff | Kind::LoopBridge | Kind::DrumBridge => 16.0,
        Kind::FilterExit | Kind::EchoOut => 8.0,
        Kind::DropCut | Kind::PowerCut | Kind::RollBuild => 4.0,
        Kind::Brake | Kind::Spinback => 2.0,
    };
    // Blends run at least the least blend, in A's bars.
    let bars = if kind.blend() { f64::max(bars, timing::blend_least(a.bar)) } else { bars };
    let end = a.heard_end();
    let room = |at: f64| ((end - at) / a.bar.max(1e-3)).floor();
    // Out: the outro, or the end of the last chorus or drop, on a phrase line with room for the window.
    let outro = a.phrase(PhraseKind::Outro, true).map(|p| p.start);
    let main = [PhraseKind::Chorus, PhraseKind::Drop]
        .iter()
        .filter_map(|&k| a.phrase(k, true))
        .map(|p| a.phrase_end(p.start))
        .reduce(f64::max);
    let fallback = end - bars * a.bar;
    let out_at = match kind {
        Kind::DropCut | Kind::LoopBridge | Kind::PowerCut | Kind::RollBuild => main.or(outro),
        _ => outro.or(main),
    }
    .filter(|&at| room(at) >= bars.min(8.0))
    .unwrap_or(fallback)
    .max(0.0);
    let bars = bars.min(room(out_at)).max(1.0);
    // In: the first drop for a cut, else the intro's start where the sound begins.
    let in_at = match kind {
        k if k.cut() => b.phrase(PhraseKind::Drop, false).map_or(b.first, |p| p.start) - bars * b.bar,
        _ => b.first.max(b.heard_start()),
    }
    .max(0.0);
    let mut p = Plan {
        kind,
        out_at,
        in_at,
        bars,
        swap: 0.0,
        rate: [0.0; 2],
        shift: 0,
        looped: None,
        double_vocal: false,
        stems: a.stems && b.stems,
        ride: None,
        curve: Curve::PRIOR,
        trigger: None,
        pad: None,
        fx: None,
        station: None,
        pattern: None,
        layers: [None; compose::MAX_EXTRA],
        loop_move: None,
        id: 0,
        meter: [a.meter, b.meter].map(|m| f64::from(m.max(1))),
    };
    tempo_and_key(a, b, &mut p, true, true);
    fit(a, b, &mut p);
    p
}

/// The tempo bend and key move of a plan: `bend` lets the tempo meet, `shift` lets the key move.
fn tempo_and_key(a: &Aura, b: &Aura, p: &mut Plan, bend: bool, shift: bool) {
    let kind = p.kind;
    let g = gap(a.bpm, b.bpm);
    let sure = a.confidence >= brain::HEARD_FIT && b.confidence >= brain::HEARD_FIT;
    p.rate = if !bend || kind.free() || kind.cut() || !a.grid || !b.grid || g.abs() > ramp_gap() {
        [0.0, 0.0]
    } else if g.abs() > TEMPO_CAP {
        // A ramped blend: each song bent alike, A eased there over the window's first half.
        if !sure || !kind.blend() {
            [0.0, 0.0]
        } else {
            let s = (1.0 + g).sqrt();
            [s - 1.0, 1.0 / s - 1.0]
        }
    } else if g.abs() > MEET_GAP {
        // Meet in the middle: each moves half way, so neither drifts far (B at +4% came home audibly).
        let mid = g * 0.5;
        [mid, (1.0 + mid) / (1.0 + g) - 1.0]
    } else {
        [0.0, 1.0 / (1.0 + g) - 1.0]
    };
    let compatible = crate::automix::key_steps(a.key, b.key) <= 1.0 || a.key.is_none() || b.key.is_none();
    p.shift = if !shift || compatible || kind.drums_only() || kind.free() || (a.stems && b.stems) {
        0
    } else {
        shift_for(a.key, b.key)
    };
}

/// What follows from a plan's window: its swap, looped bar, trigger and whether two voices may meet.
fn fit(a: &Aura, b: &Aura, p: &mut Plan) {
    let end = a.heard_end();
    if p.kind == Kind::EchoOut {
        // An echo out of a bar left nothing to ring: A was gone before B was heard, a 64 dB hole.
        p.bars = p.bars.max(ECHO_LEAST);
    }
    if (p.kind.blend() || p.kind == Kind::EchoOut) && p.out_at + p.bars * a.bar > end + 1e-6 {
        // A blend past where A is heard starts earlier, on A's bar, rather than shrinking into a cut.
        let at = end - p.bars * a.bar;
        let at = if a.grid && a.bar > 0.0 { a.first + ((at - a.first) / a.bar).floor() * a.bar } else { at };
        p.out_at = at.max(0.0);
    }
    if !p.kind.cut() {
        // B comes in where it sounds, not over a silent or fading-in start.
        p.in_at = p.in_at.max(b.heard_start().min(b.length * timing::IN_MOST));
        // And it is heard at its own level by the middle of the window, where A is down: a quiet intro under
        // A's fade-out was a hole of 7 to 15 dB.
        let half = (p.bars.min(((end - p.out_at) / a.bar.max(1e-3)).floor()).max(1.0) * 0.5).floor() * b.bar;
        let loud = b.loud_start() - half;
        if loud > p.in_at {
            // Onto B's next section line (a phrase start or a 16-bar line); four bars at a time when none is near.
            let most = b.length * timing::IN_MOST;
            let lines = (0..64).map(|i| b.first + f64::from(i) * 16.0 * b.bar);
            let line = b
                .phrases
                .iter()
                .map(|x| x.start)
                .chain(lines)
                .filter(|&t| t >= loud - 1e-6 && t <= most)
                .reduce(f64::min);
            let k = ((loud - p.in_at) / b.bar.max(1e-3) / 4.0).ceil() * 4.0;
            let step = p.in_at + k * b.bar;
            p.in_at = line.filter(|&t| t <= step + 8.0 * b.bar).unwrap_or(step).min(most).max(p.in_at);
        }
    }
    let (kind, out_at, in_at) = (p.kind, p.out_at, p.in_at);
    let bars = p.bars.min(((end - out_at) / a.bar.max(1e-3)).floor()).max(1.0);
    p.bars = bars;
    if kind == Kind::Fade {
        // A holds until B is heard at its own level: the fade crosses after B's quiet intro, not over it.
        let quiet = (b.loud_start() - in_at) / b.bar.max(1e-3);
        if quiet > 0.0 {
            p.curve.fade_mid = p.curve.fade_mid.max((quiet / bars + 0.125).min(FADE_MID_MOST) as f32);
        }
    }
    let looped = (kind == Kind::LoopBridge).then_some({
        let clean = out_at - a.bar;
        (clean, clean + a.bar)
    });
    let compatible = crate::automix::key_steps(a.key, b.key) <= 1.0 || a.key.is_none() || b.key.is_none();
    let shift = p.shift;
    let (a_v, a_n) = a.vocals(out_at, bars);
    let (b_v, b_n) = b.vocals(in_at, bars);
    let double_vocal = a_v > 0.5 && b_v > 0.5 && a_n <= 2 && b_n <= 2 && (compatible || shift != 0);
    let swap = match kind {
        k if k.cut() => bars,
        Kind::FilterExit | Kind::EchoOut => (bars * 0.5).round(),
        // The basses swap where the fade crosses.
        Kind::Fade => (bars * f64::from(p.curve.fade_mid).clamp(0.5, FADE_MID_MOST)).round(),
        _ => (bars * 0.5 / 4.0).round() * 4.0,
    }
    .min(bars);
    let beats = p.curve.beats.clamp(1.0, 8.0);
    let secs = (beats * a.bar / p.meter[0]) as f32;
    p.trigger = match kind {
        Kind::Brake => Some(((bars - beats / p.meter[0]).max(0.0), Act::Brake(secs))),
        Kind::Spinback => Some(((bars - beats / p.meter[0]).max(0.0), Act::Spin(secs))),
        _ => None,
    };
    (p.swap, p.looped, p.double_vocal) = (swap, looped, double_vocal);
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
    /// The plan's one-shot move was made.
    pub fired: bool,
    /// The moves played as engine lanes, by [`laned`] bit, so the ticks leave them alone.
    pub lanes: u8,
    /// Effect units and slots of Flow's effect moves (the plan's own, then its layers'), out on a takeover.
    pub fx_slots: [Option<(usize, usize)>; 1 + compose::MAX_EXTRA],
    /// The extra layers' one-shots made, by bit, and the live hands among them let go.
    pub layers_fired: u8,
    pub layers_let_go: u8,
    /// What Flow's effect, pattern and loop moves took, to hand back at once if the DJ takes over.
    pub undo: fx::Undo,
}

/// Bits of [`Run::lanes`].
pub mod laned {
    pub const FADE: u8 = 1;
    pub const EQ: u8 = 2;
    pub const STEMS: u8 = 4;
    pub const FILTER: u8 = 8;
    pub const ECHO: u8 = 16;
    pub const ROLL: u8 = 32;
    pub const LOOP: u8 = 64;
    /// Both decks' tempo and the next song's key, bends and all, beat by beat on their own grids.
    pub const TEMPO: u8 = 128;
}

/// Whether the plan sends the first song into the echo anywhere from `bar` on.
pub fn echoes(p: &Plan, bar: f64) -> bool {
    (0..=64).any(|i| moves(p, bar + (p.bars - bar).max(0.0) * f64::from(i) / 64.0).echo > 0.0)
}

/// Beats per step the roll and loop lanes are read at, and the grid their changes are put on.
const READ: f64 = 1.0 / 64.0;
const GRID: f64 = 0.25;

/// The plan's loop rolls from `bar` on: (size in beats, first beat, last beat), on the grid of beats counted from
/// `origin` at `bar`, so an origin on the deck's own grid puts them on its beats.
pub fn roll_steps(p: &Plan, bar: f64, origin: f64) -> Vec<(f64, f64, f64)> {
    let m = p.meter[0];
    let span = (p.bars - bar).max(0.0) * m;
    let mut out: Vec<(f64, f64, f64)> = Vec::new();
    let mut x = 0.0;
    while x <= span + READ {
        let size = moves(p, bar + x.min(span) / m).roll;
        let at = ((origin + x.min(span)) / GRID).round() * GRID;
        x += READ;
        if let Some(last) = out.last_mut() {
            last.2 = at;
            if last.0 == size {
                continue;
            }
        }
        out.push((size, at, at));
    }
    out.retain(|s| s.0 > 0.0 && s.2 > s.1);
    out
}

/// One of B's bars, `b_bar` of its own seconds, in A's seconds at the window's bends `rate`: the window is
/// counted in B's bars, so a slower B unmatched to A takes longer of A than A's own bars do.
pub fn window_bar(b_bar: f64, rate: [f64; 2]) -> f64 {
    b_bar * (1.0 + rate[0]) / (1.0 + rate[1]).max(0.1)
}

/// Beats of a deck's own grid per bar of the window, which counts B's bars: B's meter on B, and on A as many of
/// A's beats as B's bar (`b_bar` s) takes at the window's rates, against A's bar (`a_bar` s). At A's own bars, a
/// 15% tempo gap put A's echo and EQ a bar off B's rise by the window's end.
pub fn lane_beats(p: &Plan, first: bool, a_bar: f64, b_bar: f64) -> f64 {
    if !first {
        return p.meter[1];
    }
    if a_bar <= 0.0 || b_bar <= 0.0 {
        return p.meter[0];
    }
    p.meter[0] * window_bar(b_bar, p.rate) / a_bar
}

/// The beat, counted as [`roll_steps`] does, where the plan's loop is let go; None when it does not loop there.
pub fn loop_exit(p: &Plan, bar: f64, origin: f64) -> Option<f64> {
    if !moves(p, bar).looping {
        return None;
    }
    let m = p.meter[0];
    let span = (p.bars - bar).max(0.0) * m;
    let mut x = 0.0;
    while x < span && moves(p, bar + x / m).looping {
        x += READ;
    }
    Some(((origin + x.min(span)) / GRID).round() * GRID)
}

impl Run {
    /// Bars into the window at the next song's position (frames at `rate`), counted through its heard `downs`
    /// (seconds) when it has them, so bars of any length count one each.
    pub fn bars_at(&self, pos: f64, downs: &[f64], rate: f64) -> f64 {
        if downs.len() < 2 || rate <= 0.0 {
            return (pos - self.start) / self.bar.max(1.0);
        }
        let nominal = self.bar.max(1.0) / rate;
        bar_index(downs, pos / rate, nominal) - bar_index(downs, self.start / rate, nominal)
    }

    /// Whether the mix and the easing back after it are over, `bar` bars into the window.
    pub fn over(&self, bar: f64) -> bool {
        bar >= self.plan.bars + EASE_BARS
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
    /// The first song's loop roll in beats, 0 none.
    pub roll: f64,
    /// Each deck's upfader by the layers' rides, 0 to 1, 1 as the DJ left it.
    pub faders: [f32; 2],
}

/// 0 before `from`, 1 after `to`, smooth between.
fn ramp(x: f64, from: f64, to: f64) -> f32 {
    if to <= from {
        return if x >= from { 1.0 } else { 0.0 };
    }
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    (t * t * (3.0 - 2.0 * t)) as f32
}

/// Each deck's level at the mixer's smooth (constant power) crossfader, `fade` across (0 first, 1 next): a
/// quarter sine scaled by √2 and held at full, as the engine plays it.
pub fn crossfader(fade: f32) -> [f32; 2] {
    let a = fade.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    [a.cos(), a.sin()].map(|g| (g * std::f32::consts::SQRT_2).min(1.0))
}

/// The level both decks are taken down by at `fade` so the two together sum to one song's power.
pub fn trim(fade: f32) -> f32 {
    let [a, b] = crossfader(fade);
    1.0 / (a * a + b * b).sqrt().max(1.0)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The fader's share the next song opens at, 13 dB under its own level: from silence to clearly heard at one
/// instant, the one its grid is put in phase with A's at. Crept in from 27 dB under, B became heard bars later,
/// its beat by then 130-280 ms off A's across a tempo gap.
const HEARD_FADE: f32 = 0.1;

/// Bars into `p`'s window where the next song is first heard: its fader opens there, on no beat of its own,
/// so the grids are put in phase at that instant (rounded up to B's beat, B was heard up to a beat early, and
/// across a 27% tempo gap up to 200 ms off A's beat). 0 for a blend that opens at once, the window for a cut.
pub fn heard_from(p: &Plan) -> f64 {
    let steps = (p.bars.max(0.0) * 64.0).ceil() as usize;
    let Some(i) = (0..=steps).find(|&i| moves(p, i as f64 / 64.0).fade > 0.0) else { return p.bars.max(0.0) };
    // To the instant, as the fader's lane steps there (see [`lane`]): a 64th of a bar is 30 ms of B's beat.
    let (mut a, mut b) = ((i as f64 - 1.0).max(0.0) / 64.0, i as f64 / 64.0);
    for _ in 0..30 {
        let m = 0.5 * (a + b);
        if moves(p, m).fade > 0.0 {
            b = m;
        } else {
            a = m;
        }
    }
    if i == 0 { 0.0 } else { b.min(p.bars.max(0.0)) }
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
        roll: 0.0,
        faders: compose::faders(p, bar),
    };
    let (bend, shift) = compose::bends(p, bar);
    // A eases into its bend over the window's first half and B follows A's tempo: a step was heard as a jump.
    let r0 = p.rate[0] * f64::from(ramp(bar, 0.0, n * 0.5));
    let follow = (1.0 + r0) * (1.0 + p.rate[1]) / (1.0 + p.rate[0]).max(0.1) - 1.0;
    m.rate = [r0 + bend[0], follow + bend[1]];
    m.shift = m.shift.saturating_add(shift);
    let c = p.curve;
    // The curve's reach over the prior's, so the prior plays the plans as they were tuned.
    let (fx, ex) = (c.filter / Curve::PRIOR.filter, c.echo / Curve::PRIOR.echo);
    let (q0, q1) = (n * f64::from(c.fade_mid) * 0.5, n * (0.5 + f64::from(c.fade_mid) * 0.5));
    match p.kind {
        Kind::LongBlend | Kind::LoopBridge => {
            m.fade = mix(ramp(bar, 0.0, q0) * 0.5, 1.0, ramp(bar, q1, n));
            if p.stems {
                // Drums first, then the rest, the bass on the swap, the voice once the first's is gone; the
                // stems do the EQ's work, so at most three controls move at once.
                m.stems[1] = [1.0, swap, ramp(bar, n * 0.125, n * 0.375), ramp(bar, p.swap, p.swap + 2.0)];
                m.stems[0][3] = 1.0 - ramp(bar, p.swap - 2.0, p.swap);
            } else {
                m.eq[1] = [swap, mix(0.3, 1.0, ramp(bar, 0.0, n * 0.5)), mix(0.5, 1.0, ramp(bar, 0.0, n * 0.25))];
                m.eq[0][0] = 1.0 - swap;
            }
            if p.kind == Kind::LoopBridge {
                // A's highs go by its high-pass, past the swap.
                m.looping = bar < n;
                m.filter = (ramp(bar, p.swap + 1.0, n) * 0.5 * fx).min(1.0);
            } else if !p.stems {
                m.eq[0][2] = mix(1.0, 0.5, ramp(bar, p.swap, n));
            }
        }
        Kind::VocalHandoff => {
            m.fade = mix(ramp(bar, 0.0, 2.0) * 0.5, 1.0, ramp(bar, q1, n));
            if p.stems && p.ride == Some(human::VOCAL) {
                // A's voice alone over B's intro: its band out over two bars, the voice to the swap.
                let r = 1.0 - ramp(bar, 0.0, 2.0);
                m.stems[0] = [r, r, r, 1.0 - ramp(bar, p.swap, p.swap + 1.0)];
            } else if p.stems {
                m.stems[0][3] = 1.0 - ramp(bar, 0.0, 2.0);
            } else {
                m.eq[0][1] = mix(1.0, 0.35, ramp(bar, 0.0, 2.0));
            }
            m.eq[1][0] = swap;
            m.eq[0][0] = 1.0 - swap;
        }
        Kind::FilterExit => {
            // The echo is thrown a bar before B's lows come in, so three controls move at most.
            m.filter = ramp(bar, 0.0, n) * c.filter;
            m.echo = ramp(bar, n - 2.0, n - 1.0) * c.echo;
            m.fade = ramp(bar, n * 0.6, n);
            m.eq[1][0] = ramp(bar, n - 1.0, n);
        }
        Kind::DropCut => {
            // A stem riding over B's last bar: B is in a bar early, A down to that stem as it fades.
            let ride = p.ride.filter(|_| p.stems && n >= 2.0).map(|k| usize::from(k.min(3)));
            let end = if ride.is_some() { n - 1.0 } else { n };
            m.filter = (ramp(bar, 0.0, end - 0.25) * 0.6 * fx).min(1.0);
            m.echo = (ramp(bar, n - 0.5, n - 0.25) * 0.5 * ex).min(1.0);
            m.fade = if bar >= n {
                1.0
            } else if bar >= end {
                0.5
            } else {
                0.0
            };
            if let Some(k) = ride.filter(|_| bar >= end) {
                m.stems[0] = [0.0; 4];
                m.stems[0][k] = 1.0 - ramp(bar, end, n);
            }
        }
        Kind::PowerCut => {
            // The silence before B lands is at most a beat: a bar of it (2.5 s at 96 BPM) was heard as dead air.
            let gap = c.beats.clamp(0.25, 1.0) / p.meter[0];
            m.filter = (ramp(bar, 0.0, n - gap) * 0.4 * fx).min(1.0);
            m.fade = if bar >= n { 1.0 } else { 0.0 };
            if bar >= n - gap && bar < n {
                m.eq[0] = [0.0; 3];
            }
        }
        Kind::Brake | Kind::Spinback => m.fade = if bar >= n { 1.0 } else { 0.0 },
        Kind::RollBuild => {
            let from = (n - c.beats.clamp(2.0, 8.0) / p.meter[0]).max(0.0);
            let t = (bar - from) / (n - from).max(1e-3);
            if (0.0..1.0).contains(&t) {
                m.roll = if t < 0.5 {
                    1.0
                } else if t < 0.75 {
                    0.5
                } else {
                    0.25
                };
            }
            m.filter = (ramp(bar, (from - 2.0).max(0.0), n) * 0.6 * fx).min(1.0);
            m.fade = if bar >= n { 1.0 } else { 0.0 };
        }
        Kind::DrumBridge => {
            let strip = 1.0 - ramp(bar, 0.0, q0.max(STEP));
            m.fade = mix(ramp(bar, 0.0, q0) * 0.5, 1.0, ramp(bar, q1, n));
            if p.stems {
                m.stems[0] = [1.0, 1.0 - swap, strip, strip];
                m.stems[1] = [1.0, swap, ramp(bar, p.swap, n), ramp(bar, p.swap, n)];
            } else {
                m.eq[0][1] = mix(0.15, 1.0, strip);
                m.eq[0][2] = mix(0.3, 1.0, strip);
                m.eq[1][1] = mix(0.2, 1.0, ramp(bar, p.swap, n));
                m.eq[1][2] = mix(0.3, 1.0, ramp(bar, p.swap, n));
                m.eq[1][0] = swap;
                m.eq[0][0] = 1.0 - swap;
            }
        }
        Kind::Fade => {
            // Equal power, so the middle does not dip; the first's highs soften on the way out. It crosses at
            // the curve's middle, later than half way when B starts quiet.
            let mid = f64::from(c.fade_mid).clamp(0.5, FADE_MID_MOST);
            let x = (bar / n.max(1e-3)).clamp(0.0, 1.0);
            let u = if x < mid { 0.5 * x / mid } else { 0.5 + 0.5 * (x - mid) / (1.0 - mid) };
            let t = f64::from(ramp(u, 0.0, 1.0));
            m.fade = (t * std::f64::consts::FRAC_PI_2).sin().powi(2) as f32;
            m.eq[0][2] = mix(1.0, 0.6, t as f32);
            // One bass at a time, swapped at the middle: two full basslines summed were a 3.5 dB bump.
            m.eq[1][0] = swap;
            m.eq[0][0] = 1.0 - swap;
        }
        Kind::EchoOut => {
            // The echo builds over the first half (two bars at most), then B comes up under its tail, so B is
            // heard before the echo rings out, however short the window.
            let e = (n * 0.5).min(2.0);
            m.echo = (ramp(bar, 0.0, e) * 0.75 * ex).min(1.0);
            // The level stays whole: B rises on an equal-power curve from where A's lows start to go, its own
            // lows taking their place, so the tail thinning out is filled as it goes (a linear rise from the
            // echo's peak left 3 to 8 dB holes under the tail).
            let lows = ramp(bar, e * 0.5, e);
            let t = f64::from(ramp(bar, e * 0.5, n));
            m.fade = (t * std::f64::consts::FRAC_PI_2).sin().powi(2) as f32;
            // B's lows ride its fader: with the echo, A's lows and the fader, a fourth control was one too many.
            if p.stems {
                // Apart tempos too: A's voice goes out on the echo, B's drums lead and its rest follows the tail
                // within two bars.
                m.stems[0][3] = 1.0 - ramp(bar, 0.0, e * 0.5);
                let rest = ramp(bar, e, e + 2.0);
                m.stems[1] = [1.0, 1.0, rest, rest];
            } else {
                m.eq[0][0] = 1.0 - lows;
            }
        }
    }
    // B's fader opens where it is heard, not on a tail of it too quiet to be (see [`heard_from`]).
    if m.fade < HEARD_FADE {
        m.fade = 0.0;
    }
    if !p.double_vocal && !p.stems && !matches!(p.kind, Kind::VocalHandoff | Kind::EchoOut) && bar < p.swap {
        m.eq[1][1] = m.eq[1][1].min(0.5);
    }
    // The mixer's smooth crossfader holds both songs at full in its middle, two songs' power summed: the EQ
    // takes that back so the sum stays at one song's level (equal power) all the way across.
    let level = trim(m.fade);
    for side in &mut m.eq {
        for band in side.iter_mut() {
            *band *= level;
        }
    }
    if p.kind != Kind::EchoOut {
        m.echo = 0.0;
    }
    // Past the window the next song's tempo and key come home.
    let home = ramp(bar, n, n + EASE_BARS);
    m.rate[1] *= f64::from(1.0 - home);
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
            meter: 4,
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

    /// A song that fades out and ends on silence, and starts from silence: the last bars at a tenth of its level.
    fn fading(bpm: f64) -> Aura {
        let mut a = song(bpm, Edge::Beat, Edge::Ambient, 0.0);
        for (i, b) in a.bars.iter_mut().enumerate() {
            if !(2..88).contains(&i) {
                b.energy = 0.05;
            }
        }
        a
    }

    #[test]
    fn the_next_song_is_silent_until_the_instant_it_is_first_heard() {
        let (a, b) = (song(120.0, Edge::Beat, Edge::Beat, 0.0), song(97.0, Edge::Beat, Edge::Beat, 0.0));
        for kind in [Kind::Fade, Kind::EchoOut, Kind::FilterExit, Kind::DropCut, Kind::LongBlend] {
            let p = shape(&a, &b, kind, &mut 1);
            let k = heard_from(&p);
            // Silent before, at least HEARD_FADE from there on: the heard instant is where B starts to sound.
            assert!((0..64).all(|i| moves(&p, k * f64::from(i) / 64.0 - 1e-9).fade == 0.0), "{kind:?} before {k}");
            assert!(k >= p.bars || moves(&p, k).fade >= HEARD_FADE, "{kind:?} at {k}");
            assert!(k <= p.bars);
        }
        let cut = shape(&a, &b, Kind::DropCut, &mut 1);
        assert_eq!(heard_from(&cut), cut.bars);
    }

    #[test]
    fn a_lanes_run_the_window_in_b_bars_across_a_tempo_gap() {
        // A at 120 bpm (2 s bars), B at 104 (2.31 s): A's echo at window bar x is heard where B is x bars in.
        let mut p = shape(
            &song(120.0, Edge::Beat, Edge::Beat, 0.0),
            &song(104.0, Edge::Beat, Edge::Beat, 0.0),
            Kind::EchoOut,
            &mut 1,
        );
        let (a_bar, b_bar) = (2.0, 240.0 / 104.0);
        for rate in [[0.0, 0.0], [0.03, -0.02]] {
            p.rate = rate;
            let a_beat = a_bar / p.meter[0];
            for x in [1.0, 4.0, 8.0] {
                // A's seconds to A's beat x * lane_beats, against B's x bars at B's rate in A's seconds.
                let a_secs = x * lane_beats(&p, true, a_bar, b_bar) * a_beat;
                assert!((a_secs - x * window_bar(b_bar, rate)).abs() < 1e-9, "{rate:?} {x}: {a_secs}");
            }
            assert_eq!(lane_beats(&p, false, a_bar, b_bar), p.meter[1]);
        }
        // Matched, A's own bars.
        p.rate = [0.0, 0.0];
        assert!((lane_beats(&p, true, 2.0, 2.0) - p.meter[0]).abs() < 1e-12);
    }

    #[test]
    fn a_song_is_heard_from_its_sound_to_its_fade_out() {
        let a = fading(120.0);
        assert!((a.heard_end() - 176.0).abs() < 1e-9, "{}", a.heard_end());
        assert!((a.heard_start() - 4.0).abs() < 1e-9, "{}", a.heard_start());
        let plain = song(120.0, Edge::Beat, Edge::Beat, 0.0);
        assert_eq!((plain.heard_start(), plain.heard_end()), (0.0, plain.length));
    }

    /// Fades planned past A's fade-out were heard as cuts with holes of 15 dB: every blend now ends while A is
    /// heard, runs at least the least blend and has B from where it sounds.
    #[test]
    fn blends_end_while_a_is_heard_and_are_real_overlaps() {
        let (a, b) = (fading(120.0), fading(122.0));
        for kind in Kind::ALL.into_iter().filter(|k| k.blend()) {
            for seed in 1..8 {
                let p = shape(&a, &b, kind, &mut { seed });
                assert!(p.bars * a.bar >= timing::BLEND_LEAST - 1e-9, "{kind:?}: {} bars", p.bars);
                assert!(p.out_at + p.bars * a.bar <= a.heard_end() + 1e-6, "{kind:?}: {p:?}");
                assert!(p.in_at >= b.heard_start() - 1e-9, "{kind:?}: B from {}", p.in_at);
            }
        }
        for seed in 1..6 {
            let p = plan(&a, &b, None, seed, &Known::default());
            if p.kind.blend() {
                assert!(p.out_at + p.bars * a.bar <= a.heard_end() + a.bar + 1e-6, "{p:?}");
                assert!(p.bars * a.bar >= timing::BLEND_LEAST - 1e-6, "{p:?}");
            }
        }
    }

    /// A fade swaps the basslines at its middle, so the two are never summed at full.
    #[test]
    fn a_fade_swaps_the_bass() {
        let a = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        let p = shape(&a, &a, Kind::Fade, &mut 3);
        let (early, late) = (moves(&p, 0.1), moves(&p, p.bars - 0.1));
        assert_eq!((early.eq[0][0], early.eq[1][0]), (1.0, 0.0));
        assert_eq!((late.eq[0][0], late.eq[1][0]), (0.0, 1.0));
    }

    #[test]
    fn a_journal_line_holds_the_plans_curves() {
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(126.0, Edge::Beat, Edge::Beat, 0.0));
        let p = plan(&a, &b, None, 3, &Known::default());
        let v: serde_json::Value = serde_json::from_str(&journal::plan_line(&p, "song a", "song b", 3, 9)).unwrap();
        assert_eq!(v["e"], "plan");
        assert_eq!(v["a"], journal::tag("song a"));
        assert_ne!(v["a"], v["b"]);
        assert_eq!(v["curves"].as_object().unwrap().len(), lanes::CONTROLS);
        // A held curve is one number (a cut's fade jumps between reads), a moving one a list.
        let c = v["curves"].as_object().unwrap();
        assert!(c["fade"].is_number() || c["fade"].is_array());
        assert!(c.values().any(serde_json::Value::is_array), "{v}");
    }

    #[test]
    fn a_big_tempo_jump_is_never_beat_matched() {
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(90.0, Edge::Beat, Edge::Beat, 0.0));
        for s in 1..20 {
            let p = plan(&a, &b, None, s, &Known::default());
            assert!(p.rate.iter().all(|r| r.abs() <= TEMPO_CAP), "{p:?}");
            let overlap = !p.kind.free() && !p.kind.cut();
            assert!(!overlap || p.kind.drums_only(), "{p:?}");
        }
    }

    #[test]
    fn two_singing_songs_never_sing_over_each_other() {
        let (a, b) = (song(124.0, Edge::Vocal, Edge::Vocal, 0.9), song(125.0, Edge::Vocal, Edge::Vocal, 0.9));
        let mut cuts = 0;
        for s in 1..20 {
            let p = plan(&a, &b, None, s, &Known::default());
            assert!(!p.double_vocal, "{p:?}");
            cuts += usize::from(p.kind.cut());
        }
        // Singing to its last bar: a cut is a learned penalty now, so rare, not ruled out.
        assert!(cuts * 3 < 19, "{cuts} of 19 cut while it sings");
    }

    #[test]
    fn a_mix_on_one_beat_is_a_long_blend_and_the_same_seed_plans_alike() {
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(126.0, Edge::Beat, Edge::Beat, 0.0));
        let mut kinds = Vec::new();
        for s in 1..30 {
            let p = plan(&a, &b, None, s, &Known::default());
            assert_eq!(p.kind, plan(&a, &b, None, s, &Known::default()).kind);
            kinds.push(p.kind);
        }
        kinds.dedup();
        assert_eq!(kinds, [Kind::LongBlend]);
        assert_eq!(seed("A", "B"), seed("A", "B"));
        assert_ne!(seed("A", "B"), seed("B", "A"));
    }

    #[test]
    fn mixes_fit_the_song_and_tempo_stays_in_bounds() {
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(128.0, Edge::Beat, Edge::Beat, 0.0));
        for s in 1..20 {
            let p = plan(&a, &b, None, s, &Known::default());
            assert!(p.out_at >= 0.0 && p.out_at + p.bars * a.bar <= a.length + 1e-6, "{p:?}");
            assert!(p.rate.iter().all(|r| r.abs() <= TEMPO_CAP));
            if p.rate != [0.0; 2] {
                let (ta, tb) = (a.bpm * (1.0 + p.rate[0]), b.bpm * (1.0 + p.rate[1]));
                assert!((ta - tb).abs() < 0.01, "{ta} {tb}");
            }
        }
    }

    /// The log's 'stems not made in time for drop cut 2b; played without them': a near pair gets an EQ blend of
    /// 8 or 16 bars, basses swapped half way, B's drop still where the cut landed it.
    #[test]
    fn a_stem_cut_without_its_stems_becomes_an_eq_blend() {
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(126.0, Edge::Beat, Edge::Beat, 0.0));
        let cut = Plan { stems: true, ride: Some(0), ..shape(&a, &b, Kind::DropCut, &mut 3) };
        let e = eq_blend(&a, &b, &cut);
        assert_eq!(e.kind, Kind::LongBlend);
        assert!(!e.stems && e.ride.is_none() && e.fx.is_none() && e.trigger.is_none(), "{e:?}");
        assert!(e.bars == 8.0 || e.bars == 16.0, "{}", e.bars);
        assert_eq!(e.swap, e.bars * 0.5);
        assert!((e.in_at + e.bars * b.bar - (cut.in_at + cut.bars * b.bar)).abs() < 1e-9 || e.in_at == 0.0);
        // Past even a ramped blend's reach, A is filtered out over the same bars, never the cut it was.
        let far = song(165.0, Edge::Beat, Edge::Beat, 0.0);
        assert_eq!(eq_blend(&a, &far, &cut).kind, Kind::FilterExit, "too far apart to blend");
    }

    /// Keylocked decks at +4.0%, -2.3%, +1.1% on pairs 2-4% apart: each now moves half the gap, A eased in,
    /// B on A's tempo throughout, so no deck steps or drifts far.
    #[test]
    fn a_near_tempo_pair_meets_in_the_middle_without_a_step() {
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(128.0, Edge::Beat, Edge::Beat, 0.0));
        let mut p = shape(&a, &b, Kind::LongBlend, &mut 3);
        p.layers = [None; compose::MAX_EXTRA];
        assert!(p.rate.iter().all(|r| r.abs() < 0.02), "{:?}", p.rate);
        let mut was = moves(&p, 0.0);
        assert_eq!(was.rate[0], 0.0, "A starts at its own tempo");
        let mut bar = 0.0;
        while bar < p.bars + EASE_BARS + 1.0 {
            bar += 1.0 / 64.0;
            let m = moves(&p, bar);
            assert!(m.rate.iter().zip(was.rate).all(|(r, w)| (r - w).abs() < 1e-3), "a step at {bar}");
            if bar <= p.bars {
                let (ta, tb) = (a.bpm * (1.0 + m.rate[0]), b.bpm * (1.0 + m.rate[1]));
                assert!((ta - tb).abs() < 0.01, "beats apart at {bar}: {ta} {tb}");
            }
            was = m;
        }
        assert_eq!(was.rate[1], 0.0);
    }

    /// A power cut's silence is at most a beat: a bar of it was 2.5 s of dead air in the Greek set.
    #[test]
    fn a_power_cut_is_silent_for_at_most_a_beat() {
        for bpm in [96.0, 124.0, 174.0] {
            let a = song(bpm, Edge::Beat, Edge::Beat, 0.0);
            for seed in 1..12 {
                let p = shape(&a, &a, Kind::PowerCut, &mut { seed });
                let step = 1.0 / 64.0;
                let silent = (0..(p.bars / step) as usize)
                    .map(|i| moves(&p, i as f64 * step))
                    .filter(|m| m.eq[0] == [0.0; 3] && m.fade < 1.0)
                    .count() as f64
                    * step;
                assert!(silent <= 1.0 / p.meter[0] + step, "{bpm} BPM: {silent} bars of silence");
            }
        }
    }

    /// A stop left A silent bars before B came in: such a plan is refused; one holding its level is not.
    #[test]
    fn a_plan_with_a_loudness_hole_is_refused() {
        let a = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        let p = shape(&a, &a, Kind::LongBlend, &mut 5);
        assert!(!brain::hole(&a, &a, &p), "a blend holds its level: {p:?}");
        let mut q = shape(&a, &a, Kind::FilterExit, &mut 5);
        q.layers = Default::default();
        q.layers[0] = Some(compose::Layer { side: 0, mv: compose::Move::Act(0.0, Act::Brake(0.3)), words: false });
        let down = (0..(q.bars * 4.0) as usize).filter(|&i| moves(&q, i as f64 / 4.0).fade < 0.3).count();
        assert!(down < 8 || brain::hole(&a, &a, &q), "A stopped at once with B still down: {q:?}");
    }

    #[test]
    fn new_families_move_the_mixer() {
        let a = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        let cut = shape(&a, &a, Kind::PowerCut, &mut 5);
        assert_eq!(moves(&cut, cut.bars - 0.1).eq[0], [0.0; 3]);
        assert_eq!(moves(&cut, cut.bars).fade, 1.0);
        let roll = shape(&a, &a, Kind::RollBuild, &mut 5);
        assert!(moves(&roll, roll.bars - 0.01).roll > 0.0 && moves(&roll, roll.bars).roll == 0.0);
        let brake = shape(&a, &a, Kind::Brake, &mut 5);
        assert!(matches!(brake.trigger, Some((at, Act::Brake(s))) if at < brake.bars && s > 0.0));
    }

    #[test]
    fn rolls_and_loops_land_on_the_grid() {
        let a = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        let roll = shape(&a, &a, Kind::RollBuild, &mut 5);
        let steps = roll_steps(&roll, 0.0, 0.0);
        assert_eq!(steps.iter().map(|s| s.0).collect::<Vec<_>>(), [1.0, 0.5, 0.25]);
        for w in steps.windows(2) {
            assert_eq!(w[0].2, w[1].1);
        }
        assert!(steps.iter().all(|s| s.1 % GRID == 0.0 && s.2 % GRID == 0.0));
        assert!((steps[2].2 - roll.bars * 4.0).abs() <= GRID);
        let bridge = shape(&a, &a, Kind::LoopBridge, &mut 5);
        let exit = loop_exit(&bridge, 1.0, 0.0).unwrap();
        assert!(exit % GRID == 0.0 && (exit - (bridge.bars - 1.0) * 4.0).abs() <= GRID);
        assert_eq!(loop_exit(&roll, 0.0, 0.0), None);
        let shifted = roll_steps(&roll, 0.0, 10.1);
        assert!(shifted.iter().all(|s| s.1 % GRID == 0.0) && (shifted[0].1 - (steps[0].1 + 10.0)).abs() < 1e-9);
        let fx = EchoFx { release: 0.9, ring: 1.0, ..EchoFx::PRIOR };
        assert!(fx.tail() > 60.0 && EchoFx::PRIOR.tail() >= EchoFx::PRIOR.ring);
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
            // The fader opens once at the heard level, then glides.
            let opens = was.fade == 0.0 && m.fade < HEARD_FADE + 0.1;
            assert!(((m.fade - was.fade).abs() < 0.1 || opens) && (m.eq[0][0] - was.eq[0][0]).abs() < 0.1, "at {bar}");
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
            downbeats: &[],
            grid_fit: f32::NAN,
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
        // Heard bars of nine beats (2+2+2+3): the meter and the bars are theirs, the last part bar left out.
        let downs: Vec<f64> = (0..22).map(|k| f64::from(k) * 4.5).collect();
        let nine = aura(&Facts { downbeats: &downs, ..f });
        assert_eq!((nine.meter, nine.bars.len()), (9, 21));
    }

    #[test]
    fn bars_count_through_the_heard_downbeats() {
        let downs = [0.0, 2.0, 3.5, 5.5];
        assert_eq!(bar_index(&downs, 2.75, 2.0), 1.5);
        assert_eq!(bar_index(&downs, 7.5, 2.0), 4.0);
        assert_eq!(bar_time(&downs, 1.5, 2.0), 2.75);
        assert_eq!(bar_time(&downs, -1.0, 2.0), -2.0);
        assert_eq!(bar_index(&[], 6.0, 2.0), 3.0);
    }

    #[test]
    fn songs_without_a_grid_are_never_mixed_on_the_beat() {
        let mut a = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        a.grid = false;
        let b = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        for s in 1..20 {
            let p = plan(&a, &b, None, s, &Known::default());
            // No echo in Flow: A filtered or faded out, nothing beat-matched.
            assert!(matches!(p.kind, Kind::FilterExit | Kind::Fade), "{p:?}");
            assert_eq!((p.rate, p.shift, p.looped), ([0.0; 2], 0, None));
        }
        let f = shape(&a, &b, Kind::Fade, &mut 3);
        let mid = moves(&f, f.bars * 0.5);
        assert!((mid.fade - 0.5).abs() < 0.01, "equal power at the middle");
    }

    #[test]
    fn a_skip_gets_a_short_mix_on_a_bar_line_soon() {
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(124.0, Edge::Beat, Edge::Beat, 0.0));
        for s in 1..20 {
            let p = quick(&a, &b, 61.3, None, s, &Known::default());
            let k = (p.out_at - 62.0) / a.bar;
            assert!((0.0..=8.0).contains(&k) && (k - k.round()).abs() < 1e-9, "a bar line within 8, {}", p.out_at);
            assert!(p.bars <= 8.0, "{p:?}");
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

    /// Two songs summed at the crossfader's middle were 3 dB over one: the trim holds the sum at one song's
    /// power all the way across, and leaves either end alone.
    #[test]
    fn the_crossfade_sums_to_one_songs_power() {
        let heard = |fade: f32| crossfader(fade).map(|g| g * trim(fade));
        for i in 0..=100 {
            let [a, b] = heard(i as f32 / 100.0);
            assert!((a * a + b * b - 1.0).abs() < 1e-4, "{i}: {a} {b}");
        }
        let ([a0, b0], [a1, b1]) = (heard(0.0), heard(1.0));
        assert!(a0 == 1.0 && b0 == 0.0 && a1.abs() < 1e-6 && b1 == 1.0, "either end is one song alone");
        let (a, b) = (song(124.0, Edge::Beat, Edge::Beat, 0.0), song(124.0, Edge::Beat, Edge::Beat, 0.0));
        let mut seed = 3;
        let p = shape(&a, &b, Kind::Fade, &mut seed);
        let m = moves(&p, p.bars * 0.5);
        let [xa, xb] = crossfader(m.fade);
        let level = |eq: [f32; 3], x: f32| eq.iter().sum::<f32>() / 3.0 * x;
        let sum = level(m.eq[0], xa).powi(2) + level(m.eq[1], xb).powi(2);
        assert!(sum <= 1.0 + 1e-3, "the middle of a fade is not over one song: {sum}");
    }

    /// An echo out of one bar left nothing to ring, A gone before B was heard (a 64 dB hole): an echo out runs
    /// at least four bars inside A's sound, and B is all the way up by its end.
    #[test]
    fn an_echo_out_keeps_a_until_b_is_heard() {
        let (a, b) = (fading(120.0), fading(122.0));
        for seed in 1..8 {
            let p = shape(&a, &b, Kind::EchoOut, &mut { seed });
            assert!(p.bars >= ECHO_LEAST, "{p:?}");
            assert!(p.out_at + p.bars * a.bar <= a.heard_end() + 1e-6, "{p:?}");
        }
        for n in [1.0, 2.0, 4.0, 8.0] {
            let p = Plan { bars: n, ..shape(&a, &b, Kind::EchoOut, &mut 1) };
            let built = moves(&p, (n * 0.5).min(2.0) * 0.5);
            assert!(built.echo > 0.0 && built.fade == 0.0, "{n}: the echo is up before B: {built:?}");
            assert!(moves(&p, n * 0.75).fade > 0.3, "{n}: B comes up under the echo's tail");
            assert!((moves(&p, n).fade - 1.0).abs() < 1e-6, "{n}: B is all the way up as the window ends");
        }
    }

    /// B's quiet intro under A's fade-out was a hole of 7 to 15 dB: B comes in late enough to be heard at its
    /// own level by the middle of a blend, on its phrase.
    #[test]
    fn a_blend_does_not_lean_on_a_quiet_intro() {
        let a = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        let mut b = song(124.0, Edge::Ambient, Edge::Beat, 0.0);
        for x in &mut b.bars[..12] {
            x.energy = 0.15;
        }
        assert!((b.loud_start() - 24.0).abs() < 1e-9 && b.heard_start() == 0.0);
        for kind in [Kind::Fade, Kind::LongBlend, Kind::EchoOut] {
            let p = shape(&a, &b, kind, &mut 2);
            let half = (p.bars * 0.5).floor() * b.bar;
            assert!(p.in_at + half >= b.loud_start() - 1e-9, "{kind:?}: {p:?}");
            assert!((p.in_at / (4.0 * b.bar)).fract().abs() < 1e-9, "{kind:?}: on B's phrase: {}", p.in_at);
            if kind == Kind::Fade && b.loud_start() > p.in_at {
                // Still quiet as the window starts: A holds past half way, the fade crossing once B is up.
                assert!(p.curve.fade_mid > 0.5 && moves(&p, p.bars * 0.5).fade < 0.5, "{p:?}");
                assert!(p.swap > p.bars * 0.5, "the basses swap where the fade crosses: {p:?}");
            }
        }
        let plain = song(124.0, Edge::Beat, Edge::Beat, 0.0);
        let p = shape(&a, &plain, Kind::Fade, &mut 2);
        assert!((p.curve.fade_mid - 0.5).abs() < 1e-6 && (moves(&p, p.bars * 0.5).fade - 0.5).abs() < 1e-3);
    }
}
