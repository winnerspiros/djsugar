//! Flow's effects vocabulary: every musical engine effect and every FX station scene as a move with curves on
//! the deck's beats, and patterns: stabs, chops, stutters and trades between the songs, rendered to step lanes.
//! All drawn around the research priors; the bandit learns when each is fun and when it is too much.

use djsugar_engine::automation::{Pulse, SHORTEST_STEP, Shape};
use djsugar_engine::{AVAILABLE_EFFECTS, beats_value, parameter_defaults, parameter_names};

/// A lane's points: beat, value and the shape into it.
pub type LanePoints = Vec<(f64, f64, Shape)>;
use sugar_engine::station::{Release, Scene};

use super::{Kind, Plan, next};

/// Parameters a move can curve, the most any listed effect has.
pub const PARAMS: usize = 6;

/// What an effect does to a mix, for choosing, learning and the video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Wash,
    Swirl,
    Delay,
    Crush,
    Chop,
    Stop,
    Stutter,
    Motion,
    Pitch,
    Noise,
}

impl Family {
    /// The decoder's move types this family stands for (none: one the data has no rate for).
    pub fn move_types(self) -> &'static [&'static str] {
        match self {
            Self::Wash => &["reverb"],
            Self::Delay => &["echo"],
            Self::Swirl => &["filter"],
            _ => &[],
        }
    }

    pub const ALL: [Self; 10] = [
        Self::Wash,
        Self::Swirl,
        Self::Delay,
        Self::Crush,
        Self::Chop,
        Self::Stop,
        Self::Stutter,
        Self::Motion,
        Self::Pitch,
        Self::Noise,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&f| f == self).unwrap_or(0)
    }
}

/// An engine effect as Flow plays it. Its parameter names, defaults and beat-synced time knob are the
/// engine's manifest; this adds the musical part: the knob that sends it, the one a move sweeps, safe ranges,
/// tail, how rarely it is heard and what it says.
#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub name: &'static str,
    pub family: Family,
    /// The parameter that sends or mixes it in, if any; else it is in fully while on.
    pub wet: Option<usize>,
    pub sweep: usize,
    /// Safe ranges of parameters 0 to 5, normalized: feedback and resonance stay well under runaway.
    pub safe: [(f32, f32); PARAMS],
    /// Beats it rings on once off.
    pub tail: f64,
    /// 0 heard often in sets, 1 rarely: heard.md and cookbook.md (filter, echo, reverb and roll are 95 % of
    /// tasteful effects; brakes and spinbacks next to none in 22.9 hours). The flanger is the DJM's classic Beat FX:
    /// spare, but a staple of house, disco and techno builds, one slow 8-32 beat sweep into the drop.
    pub rare: f32,
    pub meaning: &'static str,
}

const FULL: (f32, f32) = (0.0, 1.0);
const FB: (f32, f32) = (0.0, 0.9);
const RES: (f32, f32) = (0.0, 0.8);

const fn fx(name: &'static str, family: Family, wet: Option<usize>, sweep: usize, tail: f64) -> Info {
    Info { name, family, wet, sweep, safe: [FULL; PARAMS], tail, rare: 0.5, meaning: "" }
}

const fn ranged(mut i: Info, k: usize, r: (f32, f32)) -> Info {
    i.safe[k] = r;
    i
}

const fn told(mut i: Info, rare: f32, meaning: &'static str) -> Info {
    i.rare = rare;
    i.meaning = meaning;
    i
}

use Family::*;

/// The effects Flow plays; the engine's utilities (metronome, loudness, balance, EQs, gains, autotune, key
/// comparison) are not moves. The plain echo is Flow's own echo lanes.
pub const TABLE: [Info; 45] = [
    told(ranged(fx("Reverb", Wash, Some(3), 0, 16.0), 0, FB), 0.15, "a wash that carries the song out"),
    told(ranged(fx("Hall", Wash, Some(3), 0, 16.0), 0, FB), 0.3, "a big room for a breakdown"),
    told(ranged(fx("Shimmer", Wash, Some(0), 2, 24.0), 1, FB), 0.6, "an ambient wash, frozen for a breakdown"),
    told(ranged(fx("Flanger", Swirl, Some(1), 2, 1.0), 3, (0.0, 0.85)), 0.4, "a jet sweep on the build"),
    told(ranged(fx("Phaser", Swirl, Some(1), 0, 1.0), 2, (0.0, 0.85)), 0.55, "a phase swirl on a long blend"),
    told(ranged(fx("Sweep", Swirl, None, 0, 0.5), 1, RES), 0.3, "a filter swept through the mix"),
    told(ranged(ranged(fx("Auto Filter", Swirl, Some(1), 2, 0.5), 3, RES), 5, (0.0, 0.5)), 0.45, "a moving filter"),
    told(ranged(ranged(fx("Ladder", Swirl, None, 0, 0.5), 1, RES), 2, (0.0, 0.5)), 0.4, "a warm ladder filter"),
    told(ranged(fx("Filter", Swirl, None, 2, 0.25), 1, (0.0, 0.7)), 0.1, "a high-pass lift"),
    told(ranged(fx("Spiral", Delay, Some(2), 0, 8.0), 1, FB), 0.5, "an echo that spirals up"),
    told(ranged(fx("Filter Echo", Delay, Some(3), 2, 8.0), 1, FB), 0.2, "a high-passed echo out"),
    told(ranged(fx("Tape Echo", Delay, Some(3), 2, 8.0), 1, FB), 0.3, "a worn tape echo out"),
    told(ranged(fx("Echo Out", Delay, None, 1, 8.0), 1, FB), 0.2, "the song cut, its echo left"),
    told(ranged(fx("Bitcrusher", Crush, None, 0, 0.0), 0, (0.2, 1.0)), 0.6, "grit on the bar before a cut"),
    told(ranged(fx("Drive", Crush, None, 0, 0.0), 0, (0.0, 0.7)), 0.6, "the song pushed hot"),
    told(ranged(fx("Compressor", Crush, Some(3), 0, 0.0), 0, (0.0, 0.6)), 0.5, "a pump that glues"),
    told(fx("Gate", Chop, Some(1), 0, 0.0), 0.5, "the beat chopped before a switch"),
    told(fx("Pump", Chop, Some(1), 0, 0.0), 0.6, "a sidechain pump"),
    told(fx("Glitch", Stutter, Some(1), 1, 0.0), 0.7, "stutters and skips on a build"),
    told(fx("Roll", Stutter, None, 0, 0.0), 0.2, "a roll of the last beat"),
    told(fx("Rev Roll", Stutter, None, 0, 0.0), 0.6, "a reversed roll"),
    told(fx("Tremolo", Motion, Some(1), 0, 0.0), 0.7, "a throb in time"),
    told(fx("Autopan", Motion, Some(1), 0, 0.0), 0.7, "the song swung side to side"),
    told(fx("Chorus", Motion, Some(1), 1, 0.5), 0.7, "width on a thin intro"),
    told(fx("Tape Stop", Stop, Some(1), 0, 0.0), 0.8, "the tape slowing to a stop"),
    told(fx("Brake", Stop, None, 0, 0.0), 0.9, "a vinyl brake"),
    told(fx("Backspin", Stop, Some(1), 0, 0.0), 0.9, "a spin back to the drop"),
    told(fx("Pitch Shift", Pitch, Some(1), 0, 0.5), 0.7, "a pitch riser"),
    told(ranged(fx("Noise", Noise, Some(0), 1, 0.5), 2, RES), 0.35, "a noise riser up the build"),
    told(ranged(fx("White Noise", Noise, Some(0), 1, 0.5), 2, RES), 0.45, "a white noise riser"),
    told(fx("Delay", Delay, Some(3), 1, 4.0), 0.4, "one repeat thrown on the beat"),
    told(ranged(fx("Ping Pong", Delay, Some(3), 1, 8.0), 1, FB), 0.35, "repeats bouncing left and right"),
    told(ranged(fx("Helix", Delay, Some(3), 1, 8.0), 1, (0.0, 0.9)), 0.6, "a caught beat looping on"),
    told(ranged(fx("Triplet Filter", Swirl, Some(1), 1, 0.25), 2, RES), 0.6, "a filter swung in triplets"),
    told(fx("Triplet Roll", Stutter, None, 0, 0.0), 0.6, "a roll in triplets"),
    told(fx("Reverse", Stutter, Some(1), 1, 0.0), 0.7, "the beat played backwards"),
    told(fx("Mobius", Noise, Some(1), 1, 0.0), 0.7, "an endless rising tone"),
    told(ranged(fx("Barber Pole", Swirl, Some(1), 1, 0.5), 2, (0.0, 0.85)), 0.6, "a flanger rising for ever"),
    told(fx("Stretch", Stop, Some(3), 0, 0.0), 0.85, "the song stretched to a crawl"),
    told(fx("Freeze", Wash, Some(3), 3, 1.0), 0.7, "a moment frozen into a cloud"),
    told(fx("Ring Mod", Crush, Some(1), 0, 0.0), 0.85, "a metallic ring"),
    told(ranged(fx("Formant", Swirl, Some(4), 1, 0.25), 3, RES), 0.75, "the song made to talk"),
    told(ranged(ranged(fx("Peak Filter", Swirl, None, 0, 0.25), 1, RES), 2, (0.0, 0.6)), 0.6, "a resonant peak swept"),
    told(fx("Bouncer", Stutter, Some(3), 1, 0.0), 0.8, "a beat bouncing to rest"),
    told(ranged(fx("Wormhole", Wash, Some(0), 0, 16.0), 0, (0.0, 0.9)), 0.6, "the song sucked into a tunnel"),
];

/// Whether the engine syncs the effect's time knob to the beat.
pub fn synced(i: &Info) -> bool {
    beats_value(f64::from(loaded(i)), 1.0).is_some()
}

/// The engine's `loaded_effect` value of an effect by name, 0 if the engine lacks it.
pub fn loaded(i: &Info) -> u8 {
    AVAILABLE_EFFECTS.iter().position(|n| *n == i.name).map_or(0, |k| (k + 1) as u8)
}

/// How many parameters the engine gives the effect, at most [`PARAMS`].
fn count(i: &Info) -> usize {
    parameter_names(f64::from(loaded(i))).len().min(PARAMS)
}

/// A parameter's course over a move, normalized.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    pub from: f32,
    pub to: f32,
    pub shape: Shape,
}

impl Sweep {
    pub const fn hold(v: f32) -> Self {
        Self { from: v, to: v, shape: Shape::Linear }
    }
}

/// An effect played on one deck of a mix: loaded into a free slot of that deck's pad unit, its send and
/// parameters as lanes on the deck's grid, rung out and unloaded after.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FxMove {
    /// Into [`TABLE`].
    pub effect: u8,
    /// On the next song rather than the first.
    pub next: bool,
    /// The bar of the window it starts on, and its beats.
    pub at: f64,
    pub beats: f64,
    pub params: [Sweep; PARAMS],
    pub wet: Sweep,
    /// A rhythm switching it, or its send, on and off.
    pub chop: Option<Rhythm>,
}

impl FxMove {
    pub fn info(&self) -> &'static Info {
        &TABLE[usize::from(self.effect) % TABLE.len()]
    }

    /// Beats from the window's start to when it may be unloaded: its tail rung out, 60 dB down at its feedback.
    pub fn done(&self) -> f64 {
        let i = self.info();
        let fb = if i.family == Delay { f64::from(self.params[1].to.max(self.params[1].from)) } else { 0.0 };
        let repeats = if fb > 0.01 { (1e-3f64).ln() / fb.min(0.95).ln() } else { 0.0 };
        self.at * 4.0 + self.beats + FALL + i.tail.max(repeats.min(64.0)) + 1.0
    }
}

/// Beats a next-song send falls over once its move is done.
pub const FALL: f64 = 1.0;

/// A move of the FX station on the main mix: a scene, its X and Y pads and dial as curves, how it lets go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StationMove {
    pub scene: Scene,
    pub at: f64,
    pub beats: f64,
    pub x: Sweep,
    pub y: Sweep,
    pub dial: Sweep,
    pub release: Option<Release>,
}

/// The family a station scene sounds like.
pub fn scene_family(s: Scene) -> Family {
    match s {
        Scene::Echo | Scene::HpfEcho | Scene::LpfEcho => Delay,
        Scene::CrushEcho | Scene::Drive => Crush,
        Scene::SpiralUp | Scene::SpiralDown | Scene::Flanger | Scene::Phaser | Scene::Filter => Swirl,
        Scene::Noise => Noise,
        Scene::ReverbUp | Scene::ReverbDown => Wash,
        Scene::Roll => Stutter,
        Scene::Gater => Chop,
        Scene::Pitch => Pitch,
    }
}

/// A base rhythm: steps of `div` beats, swung, shrinking by `accel` each step (to ping-pong phrases or a
/// roll), each played with a chance moving from `density[0]` to `density[1]`, held for `duty` of the step.
/// The engine's pulse lanes play it on the audio thread, as many steps as it has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rhythm {
    pub div: f64,
    pub steps: u16,
    pub swing: f32,
    pub accel: f32,
    pub density: [f32; 2],
    pub duty: f32,
    pub seed: u32,
}

/// The shortest step, a sixteenth of a beat.
const SHORTEST: f64 = SHORTEST_STEP;

impl Rhythm {
    /// The engine pulse playing it from beat `start`, pressing `on` over `off` (or flipping, to trade).
    pub fn pulse(&self, start: f64, on: f64, off: f64, toggle: bool) -> Pulse {
        Pulse {
            start,
            div: self.div,
            steps: self.steps,
            swing: f64::from(self.swing),
            accel: f64::from(self.accel),
            density: self.density.map(f64::from),
            duty: f64::from(self.duty),
            seed: self.seed,
            on,
            off,
            toggle,
            every: 1,
            phase: 0,
        }
    }

    /// Its steps from the start: (beat, length, played), as the engine plays them.
    pub fn steps(&self) -> Vec<(f64, f64, bool)> {
        self.pulse(0.0, 1.0, 0.0, false).steps().collect()
    }

    pub fn beats(&self) -> f64 {
        self.pulse(0.0, 1.0, 0.0, false).beats()
    }

    pub fn played(&self) -> usize {
        self.steps().iter().filter(|s| s.2).count()
    }

    /// The share of its steps played.
    pub fn density(&self) -> f32 {
        self.played() as f32 / f32::from(self.steps.max(1))
    }
}

/// A one-shot sound a pattern stabs: one of the sampler's own sounds, or one from the pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stab {
    /// The sampler's built-in sounds in slots 1 to 8.
    Builtin(u8),
    Pack(&'static str),
}

/// The built-in sounds by slot, and how tonal each is (a clash risk off key).
const BUILTINS: [(&str, f32); 8] = [
    ("kick", 0.2),
    ("snare", 0.0),
    ("clap", 0.0),
    ("hat", 0.0),
    ("horn", 0.6),
    ("siren", 0.8),
    ("laser", 0.5),
    ("crash", 0.0),
];

impl Stab {
    pub fn name(self) -> &'static str {
        match self {
            Self::Builtin(k) => BUILTINS[usize::from(k) % 8].0,
            Self::Pack(p) => p,
        }
    }

    /// How well it suits the pair, about -1 to 1: its key against the song's, the genre's taste for horns
    /// (genres.md: dancehall, baile funk, hip-hop; heard.md: sample hits under 1.5 an hour elsewhere).
    pub fn fit(self, genre: Option<&str>, key_off: Option<i32>) -> f32 {
        let tonal = match self {
            Self::Builtin(k) => BUILTINS[usize::from(k) % 8].1,
            Self::Pack(p) if p.contains("/bass/") || p.contains("/keys/") => 1.0,
            Self::Pack(_) => 0.0,
        };
        let clash = key_off.map_or(0.5, |k| (k.abs() as f32 / 6.0).min(1.0)) * tonal;
        let horn = matches!(self, Self::Builtin(4..=6));
        let words = ["dancehall", "reggae", "baile", "hip", "rap", "trap", "turntabl", "mashup"];
        let likes = genre.map(str::to_lowercase).is_some_and(|g| words.iter().any(|w| g.contains(w)));
        let taste = match (horn, likes) {
            (true, true) => 0.5,
            (true, false) => -0.5,
            _ => 0.2,
        };
        taste - clash
    }
}

/// The stabs a pattern may choose from for a song with tonic `key` (0 C to 11 B): the sampler's sounds and
/// the pack's drums, sub and keys nearest the key, each with how far off key it is in semitones.
pub fn stabs(key: Option<u8>) -> Vec<(Stab, Option<i32>)> {
    let mut out: Vec<(Stab, Option<i32>)> = (0..8).map(|k| (Stab::Builtin(k), None)).collect();
    out.extend(super::pads::DRUMS.iter().map(|&p| (Stab::Pack(p), None)));
    if let Some(t) = key {
        out.extend(super::pads::tonal(i32::from(t)).into_iter().map(|(p, off)| (Stab::Pack(p), Some(off))));
    }
    out
}

/// What a pattern plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Stabs of a sampler sound.
    Pad(Stab),
    /// Re-triggered rolls, as a ladder of sizes back and forth when `ladder`.
    Loop {
        ladder: bool,
    },
    /// The songs trading an EQ band (0 low, 1 mid, 2 high), a stem, or the crossfader on each step.
    Eq(u8),
    Stem(u8),
    Fader,
    /// The first song jumping between two of its hot cues.
    Cue,
}

impl Target {
    pub fn trades(self) -> bool {
        matches!(self, Self::Eq(_) | Self::Stem(_) | Self::Fader)
    }
}

/// A rhythm on a target, from a bar of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pattern {
    pub rhythm: Rhythm,
    pub target: Target,
    pub at: f64,
}

/// A control a trade may play on: the crossfader, or a deck's EQ band or stem (0 the first song, 1 the next).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Fade,
    Eq(usize, u8),
    Stem(usize, u8),
}

impl Key {
    fn side(self) -> usize {
        match self {
            Self::Fade => 0,
            Self::Eq(s, _) | Self::Stem(s, _) => s,
        }
    }
}

/// The pulse a traded control plays from the window's start: the side heard flipping on each played step,
/// `heard` on this side's turns, else `quiet`; the first song's turn first.
pub fn traded(plan: &Plan, key: Key, heard: f64, quiet: f64) -> Option<Pulse> {
    let p = super::compose::trade_on(plan, key)?;
    let (a, b) = if key.side() == 0 { (heard, quiet) } else { (quiet, heard) };
    Some(p.rhythm.pulse(p.at * 4.0, a, b, true))
}

/// A roll ladder's sizes: each played step steps the size down, then back up, `base` beats at the top.
pub fn ladder(r: &Rhythm, base: f64, back: bool) -> Vec<(f64, f64, f64)> {
    let mut out = Vec::new();
    let mut k = 0i32;
    let mut down = true;
    let q = r.pulse(0.0, 1.0, 0.0, false);
    for (t, len, played) in q.steps() {
        if !played {
            continue;
        }
        out.push((base * 0.5f64.powi(k), t, t + q.held(len)));
        if back {
            if down && k >= 3 {
                down = false;
            } else if !down && k == 0 {
                down = true;
            }
            k += if down { 1 } else { -1 };
        }
    }
    out
}

/// A curve's lane from beat `start` over `beats`: a breakpoint at each end, with the sweep's shape.
fn course(s: Sweep, start: f64, beats: f64) -> [(f64, f64, Shape); 2] {
    [(start, f64::from(s.from), Shape::Hold), (start + beats.max(SHORTEST), f64::from(s.to), s.shape)]
}

/// A lane: breakpoints in beats from the window's start, and a rhythm the engine plays over them.
pub type Steps = (Vec<(f64, f64, Shape)>, Option<Pulse>);

/// An effect move's lanes: (parameter index or `None` for the switch, its lane). Every parameter is held
/// from the start, as a load resets them; the send rises and, on the next song, falls after; a chop pulses
/// the send, or the switch with none.
pub fn fx_lanes(m: &FxMove) -> Vec<(Option<usize>, Steps)> {
    let i = m.info();
    let (start, end) = (m.at * 4.0, m.at * 4.0 + m.beats);
    let mut out = Vec::new();
    for (k, s) in m.params.iter().enumerate().take(count(i)) {
        if Some(k) != i.wet {
            out.push((Some(k), (course(*s, start, m.beats).to_vec(), None)));
        }
    }
    let chop = |hi: f64| m.chop.map(|r| r.pulse(start, hi, 0.0, false));
    if let Some(w) = i.wet {
        let hi = f64::from(m.wet.to.max(m.wet.from));
        let mut pts = course(m.wet, start, m.beats).to_vec();
        if m.next {
            pts.push((end + FALL, 0.0, Shape::SCurve));
        }
        out.push((Some(w), (pts, chop(hi))));
    }
    let pulse = if i.wet.is_none() { chop(1.0) } else { None };
    out.push((None, (vec![(start, 1.0, Shape::Hold), (m.done() - 1.0, 0.0, Shape::Hold)], pulse)));
    out
}

/// How hot a move leaves the deck: the share of its pregain to take off for headroom, by send.
pub fn headroom(m: &FxMove) -> f32 {
    let w = m.wet.to.max(m.wet.from).clamp(0.0, 1.0);
    match m.info().family {
        Wash | Delay | Noise => 0.25 * w,
        // The drive and crusher come out level with the dry (within about 0.5 dB on music) and the compressor about
        // 1 dB up, so a 30 % trim was a 3 dB hole in the mix under the grit.
        Crush => 0.1,
        _ => 0.0,
    }
}

/// The bands a move's unit sends through its effect (low, mid, high; see the engine's `band_low`): an echo or reverb
/// on the mids and highs only, as a DJ presses a DJM's LOW button off, so its repeats and tail never muddy the kick
/// and bass. An effect that cuts the song (Echo Out) or freezes it (Shimmer) takes every band.
pub fn bands(m: &FxMove) -> [f64; 3] {
    const KEEP_LOWS_DRY: [&str; 5] = ["Reverb", "Hall", "Spiral", "Filter Echo", "Tape Echo"];
    if KEEP_LOWS_DRY.contains(&m.info().name) { [0.0, 1.0, 1.0] } else { [1.0; 3] }
}

/// The engine's band controls, in [`bands`]'s order.
pub const BAND_CONTROLS: [&str; 3] = ["band_low", "band_mid", "band_high"];

/// What Flow's moves took over, to hand back at once if the DJ takes the decks: each song's deck gain and key
/// lock (while looped) as they were, and the samplers stabbed with their levels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Undo {
    pub gain: [Option<f64>; 2],
    pub looped: [Option<f64>; 2],
    pub samplers: [Option<(usize, f64)>; 4],
    /// The sample loop has been sent, on its sampler or the deck.
    pub sample_loop: bool,
}

/// A free slot of a unit for Flow's move: never the first (the pads' and echo's), never one with an effect
/// in or on, so a unit the DJ uses is not taken.
pub fn free_slot(slots: &[(u8, bool)]) -> Option<usize> {
    (1..slots.len()).find(|&s| slots[s].0 == 0 && !slots[s].1)
}

/// The family heard now and how much, `bar` bars into the window, for the video; a loop by its rate.
pub fn heard(p: &Plan, bar: f64) -> Option<(Family, f32)> {
    let beat = bar * 4.0;
    let inside = |at: f64, beats: f64| beat >= at * 4.0 && beat < at * 4.0 + beats;
    if let Some(m) = p.fx.filter(|m| inside(m.at, m.beats)) {
        let t = ((beat - m.at * 4.0) / m.beats.max(SHORTEST)) as f32;
        return Some((m.info().family, m.wet.from + (m.wet.to - m.wet.from) * t.clamp(0.0, 1.0)));
    }
    if let Some(l) = p.loop_move.filter(|l| inside(l.at, l.beats)) {
        // Glitch rising with the loop's rate: none at a bar, all of it at a buzz.
        let size = l.size(beat - l.at * 4.0);
        return Some((Stutter, ((-size.log2() as f32 + 2.0) / 8.0).clamp(0.05, 1.0)));
    }
    if let Some(s) = p.station.filter(|s| inside(s.at, s.beats)) {
        return Some((scene_family(s.scene), s.dial.to.max(s.dial.from)));
    }
    p.pattern.filter(|q| inside(q.at, q.rhythm.beats())).map(|q| (Stutter, q.rhythm.density()))
}

/// Uniform in `lo..hi`.
fn within(seed: &mut u64, lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * next(seed)
}

/// A value drawn `by` around `v`, kept in `r`.
fn around(seed: &mut u64, v: f32, by: f32, r: (f32, f32)) -> f32 {
    (v + (next(seed) * 2.0 - 1.0) * by).clamp(r.0, r.1)
}

fn shape(seed: &mut u64) -> Shape {
    [Shape::Linear, Shape::SCurve, Shape::Exp][(next(seed) * 3.0) as usize % 3]
}

/// Bars drawn in `lo..hi`, whole.
fn span(seed: &mut u64, lo: f64, hi: f64) -> f64 {
    (lo + (hi - lo) * f64::from(next(seed))).round().max(1.0)
}

/// Where in the window a family is played, by bar and beats, and on which song (cookbook.md): a wash or
/// echo out over the first's last 1-4 bars, a filter or swirl over 4-8, a riser over the build, a crush or
/// chop on the bar before the cut, a stop over the last 1-2 beats, motion across.
fn placed(f: Family, kind: Kind, bars: f64, seed: &mut u64) -> (bool, f64, f64) {
    match f {
        Wash | Delay => {
            let b = span(seed, 1.0, bars.clamp(1.0, 4.0));
            (false, (bars - b).max(0.0), b * 4.0)
        }
        Swirl => {
            let b = span(seed, 4.0, bars.clamp(4.0, 8.0)).min(bars.max(1.0));
            (next(seed) < 0.2, (bars - b).max(0.0), b * 4.0)
        }
        Noise | Pitch => {
            let b = span(seed, 2.0, bars.clamp(2.0, 8.0)).min(bars.max(1.0));
            (false, (bars - b).max(0.0), b * 4.0)
        }
        Crush | Chop => {
            let next_song = next(seed) < 0.3;
            (next_song, if next_song { bars } else { (bars - 1.0).max(0.0) }, 4.0)
        }
        Stop => {
            let beats = f64::from(1u8 + u8::from(next(seed) < 0.5));
            (false, (bars - beats / 4.0).max(0.0), beats)
        }
        Stutter => {
            let beats = if kind == Kind::RollBuild { 4.0 } else { span(seed, 1.0, 4.0) * 4.0 };
            (false, (bars - beats / 4.0).max(0.0), beats)
        }
        Motion => (next(seed) < 0.5, 0.0, (bars * 4.0).max(4.0)),
    }
}

pub const FLANGER: &str = "Flanger";

/// Where a flanger goes: on the first song's last 8, 16 or 32 beats (2, 4 or 8 bars) up to the window's end,
/// the build into the next song's drop, never on the next song (it lands clean).
fn flanged(bars: f64, seed: &mut u64) -> (bool, f64, f64) {
    let beats: f64 = [8.0, 16.0, 16.0, 32.0][(next(seed) * 4.0) as usize % 4];
    let beats = (beats.min(bars.max(1.0) * 4.0) / 4.0).floor().max(1.0) * 4.0;
    (false, (bars - beats / 4.0).max(0.0), beats)
}

/// How a genre takes a flanger sweep, -1 to 1: house, disco, funk and techno builds use it (the French house
/// and disco-edit sound), the rest little and pop, rap or Latin sets next to never.
pub fn flanger_genre(genre: Option<&str>) -> f32 {
    let Some(g) = genre.map(str::to_lowercase) else { return 0.0 };
    let has = |w: &[&str]| w.iter().any(|w| g.contains(w));
    if has(&["house", "disco", "funk", "techno", "garage"]) {
        1.0
    } else if has(&["trance", "electro", "breaks", "edm", "drum", "dnb"]) {
        0.0
    } else {
        -0.5
    }
}

/// An effect as [`sample_fx`] draws it (curves around the manifest defaults, sends mostly 25-40 %), its family
/// picked by the move prior's rates lifted by the types already `moving`.
pub fn sample_fx_like(kind: Kind, bars: f64, moving: &[&str], seed: &mut u64) -> FxMove {
    let families: Vec<&[&str]> = Family::ALL.iter().map(|f| f.move_types()).collect();
    let want = Family::ALL[super::move_prior::get().pick(&families, moving, next(seed))];
    let mut f = sample_fx(kind, bars, seed);
    for _ in 0..TABLE.len() * 2 {
        if f.info().family == want {
            break;
        }
        f = sample_fx(kind, bars, seed);
    }
    f
}

pub fn sample_fx(kind: Kind, bars: f64, seed: &mut u64) -> FxMove {
    let effect = ((next(seed) * TABLE.len() as f32) as usize).min(TABLE.len() - 1);
    sample_effect(effect, kind, bars, seed)
}

/// A flanger move as [`sample_fx`] draws one, for a blend's build.
pub fn sample_flanger(kind: Kind, bars: f64, seed: &mut u64) -> FxMove {
    let effect = TABLE.iter().position(|i| i.name == FLANGER).unwrap_or(0);
    sample_effect(effect, kind, bars, seed)
}

fn sample_effect(effect: usize, kind: Kind, bars: f64, seed: &mut u64) -> FxMove {
    let i = &TABLE[effect];
    let id = f64::from(loaded(i));
    let defaults = parameter_defaults(id);
    let (next_song, at, beats) =
        if i.name == FLANGER { flanged(bars, seed) } else { placed(i.family, kind, bars, seed) };
    let mut params = [Sweep::hold(0.0); PARAMS];
    for (k, p) in params.iter_mut().enumerate().take(count(i)) {
        let d = defaults.get(k).map_or(0.5, |&d| d as f32).clamp(i.safe[k].0, i.safe[k].1);
        *p = Sweep::hold(d);
    }
    let r = i.safe[i.sweep];
    let from = around(seed, params[i.sweep].from, 0.15, r);
    // Most moves open up as they go; a stop, or a fall the other way. A crush builds into the cut, as a DJ rides it:
    // a drive or compressor's amount goes up, a bitcrusher's bit depth down.
    let falls = i.family == Stop || i.name == "Bitcrusher";
    let dir = if falls || (i.family != Crush && next(seed) < 0.25) { -1.0 } else { 1.0 };
    params[i.sweep] = Sweep { from, to: (from + dir * within(seed, 0.15, 0.6)).clamp(r.0, r.1), shape: shape(seed) };
    // A flanger's one slow sweep spans the build, as on a DJM (8-32 beats); the others' times are short.
    let time =
        if i.name == FLANGER { beats } else { [0.5, 1.0, 0.5, 1.0, 0.25, 2.0, 4.0][(next(seed) * 7.0) as usize % 7] };
    if let Some((k, v)) = beats_value(id, time) {
        params[k] = Sweep::hold(v as f32);
    }
    if i.name == "Shimmer" && next(seed) < 0.4 {
        params[5] = Sweep { from: 0.0, to: 1.0, shape: Shape::Hold };
    }
    let peak = if next(seed) < 0.8 { within(seed, 0.25, 0.45) } else { within(seed, 0.45, 0.8) };
    let wet = match i.family {
        Crush | Chop | Stop | Stutter => Sweep::hold(peak.max(0.6)),
        _ => Sweep { from: within(seed, 0.0, 0.15), to: peak, shape: shape(seed) },
    };
    let chop = (matches!(i.family, Chop | Stutter | Crush | Motion) && next(seed) < 0.35).then(|| rhythm(seed));
    FxMove { effect: effect as u8, next: next_song, at, beats, params, wet, chop }
}

/// A station move: any scene, its pads swept, let go as an echo or a brake only on a cut.
pub fn sample_station(kind: Kind, bars: f64, seed: &mut u64) -> StationMove {
    let scene = Scene::ALL[((next(seed) * Scene::ALL.len() as f32) as usize).min(Scene::ALL.len() - 1)];
    let b = f64::from(within(seed, 1.0, bars.clamp(1.0, 8.0) as f32)).round();
    let sweep = |seed: &mut u64| {
        let from = within(seed, 0.1, 0.6);
        Sweep { from, to: (from + within(seed, 0.1, 0.5)).min(1.0), shape: shape(seed) }
    };
    let (x, y) = (sweep(seed), sweep(seed));
    let dial = Sweep { from: within(seed, 0.0, 0.3), to: within(seed, 0.4, 0.8), shape: shape(seed) };
    let release =
        (kind.cut() && next(seed) < 0.4).then(|| if next(seed) < 0.7 { Release::Echo } else { Release::Brake });
    // A release takes the whole mix: it lets go a bar before the next song comes in.
    let end = if release.is_some() { bars - 1.0 } else { bars };
    StationMove { scene, at: (end - b).max(0.0), beats: b.min(end.max(1.0)) * 4.0, x, y, dial, release }
}

/// A rhythm drawn around the priors: eighths and sixteenths most, triplets, bars for ping-pong phrases;
/// any number of steps, more of them rarer.
pub fn rhythm(seed: &mut u64) -> Rhythm {
    const DIVS: [f64; 8] = [0.5, 0.25, 1.0, 1.0 / 3.0, 1.0 / 6.0, 2.0, 4.0, 8.0];
    let div = DIVS[((next(seed) * next(seed)) * DIVS.len() as f32) as usize % DIVS.len()];
    let accel = if next(seed) < 0.35 { within(seed, 0.05, 0.4) } else { 0.0 };
    let lo = within(seed, 0.4, 1.0);
    Rhythm {
        div,
        steps: (2.0 + 62.0 * next(seed).powi(2)) as u16,
        swing: if next(seed) < 0.3 { within(seed, 0.0, 0.3) } else { 0.0 },
        accel,
        density: [lo, (lo + within(seed, -0.2, 0.4)).clamp(0.2, 1.0)],
        duty: within(seed, 0.3, 0.9),
        seed: (next(seed) * 65536.0) as u32,
    }
}

/// A pattern for a plan, any target (a stab from `stabs`), ending on the window's end or a bar inside it.
pub fn sample_pattern(bars: f64, stems: bool, stabs: &[(Stab, Option<i32>)], seed: &mut u64) -> Pattern {
    let pick = (next(seed) * 9.0) as u8;
    let stab = stabs.get((next(seed) * stabs.len() as f32) as usize).map_or(Stab::Builtin(0), |s| s.0);
    let target = match pick {
        0 => Target::Pad(stab),
        1 => Target::Loop { ladder: false },
        2 => Target::Loop { ladder: true },
        3 | 4 => Target::Eq((next(seed) * 3.0) as u8 % 3),
        5 if stems => Target::Stem((next(seed) * 4.0) as u8 % 4),
        7 => Target::Cue,
        _ => Target::Fader,
    };
    let mut rhythm = rhythm(seed);
    // A pattern fits its window.
    while rhythm.beats() > bars * 4.0 && rhythm.steps > 2 {
        rhythm.steps -= 1;
    }
    let len = rhythm.beats() / 4.0;
    let end = if next(seed) < 0.6 { bars } else { (bars * f64::from(within(seed, 0.3, 1.0))).round() };
    Pattern { rhythm, target, at: (end - len).max(0.0) }
}

/// How a loop move lets go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopEnd {
    /// Back to the song where it would be.
    Cut,
    /// On the window's end, into the next song's drop.
    Drop,
    /// Grown back to where it began first.
    Grow,
    /// The deck braked to a stop as the window ends.
    Brake,
}

/// A loop held and sized by a lane: any length from bars down to a few milliseconds (a pitched buzz) and
/// back, smoothly or in halvings; shrinking, growing, or out and back (`via`, then `to`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoopMove {
    pub next: bool,
    pub at: f64,
    pub beats: f64,
    /// Sizes in beats: where it starts, turns and ends.
    pub from: f64,
    pub via: f64,
    pub to: f64,
    pub shape: Shape,
    /// Halving or doubling in steps, else a smooth sweep.
    pub stepped: bool,
    /// Its start moves along with the song, a beat at a time, rather than staying put.
    pub follow: bool,
    pub release: LoopEnd,
    /// A tonal loop is tuned to the key of this song (0 the first, 1 the next).
    pub tune: Option<usize>,
    /// The only stem left playing while it loops (0 drums, 1 bass, 2 other, 3 vocals).
    pub stem: Option<u8>,
    /// It loops Flow's captured sample layer on its sampler, not a deck (a deck's loop when none plays).
    pub sample: bool,
}

/// What a loop length sounds like, short to long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopKind {
    /// Audio rate: a pitched tone whose pitch is one over the length.
    Tone,
    /// 1/16 to 1/32: fast stutter and glitch, riser-like.
    Glitch,
    /// 1/8 to 1/4: rolls and snare-roll builds.
    Roll,
    /// 1/2 to 1 beat: stutter and rhythmic repetition.
    Stutter,
    /// 2 beats to a bar: a phrase or vocal line again, a groove locked.
    Phrase,
    /// 2 to 8 bars: an intro or outro extended, a groove held for a blend.
    Bars,
}

impl LoopKind {
    pub const ALL: [Self; 6] = [Self::Tone, Self::Glitch, Self::Roll, Self::Stutter, Self::Phrase, Self::Bars];

    pub fn of(beats: f64, bpm: f64) -> Self {
        match beats {
            _ if rate(beats, bpm) >= TONAL_HZ => Self::Tone,
            b if b < 0.1 => Self::Glitch,
            b if b < 0.4 => Self::Roll,
            b if b < 1.5 => Self::Stutter,
            b if b < 6.0 => Self::Phrase,
            _ => Self::Bars,
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&k| k == self).unwrap_or(0)
    }
}

/// Repeats a second above which a loop is heard as a pitch, not a rhythm: past a 1/32 beat glitch up to 185 BPM.
pub const TONAL_HZ: f64 = 100.0;
/// The engine's shortest loop, in seconds.
const SHORTEST_LOOP: f64 = 0.002;

/// How often a loop of `beats` repeats a second at `bpm`.
pub fn rate(beats: f64, bpm: f64) -> f64 {
    bpm / 60.0 / beats.max(1e-6)
}

/// The tone a loop's rate sounds as, against a key's tonic: semitones off the nearest tonic, -6 to 6.
pub fn off_key(hz: f64, tonic: u8) -> f64 {
    let note = 12.0 * (hz / 440.0).log2() + 9.0;
    (note - f64::from(tonic) + 6.0).rem_euclid(12.0) - 6.0
}

/// The loop length nearest `beats` whose tone is the tonic, at most a semitone away.
pub fn tuned(beats: f64, bpm: f64, tonic: u8) -> f64 {
    let hz = rate(beats, bpm);
    beats * 2f64.powf(off_key(hz, tonic) / 12.0)
}

impl LoopMove {
    /// Its length `t` beats in: out to `via` over the first part, on to `to`, halving in steps when stepped.
    pub fn size(&self, t: f64) -> f64 {
        let x = (t / self.beats.max(SHORTEST)).clamp(0.0, 1.0);
        let turn = if self.via == self.to { 1.0 } else { 0.6 };
        let (a, b, k) =
            if x < turn { (self.from, self.via, x / turn) } else { (self.via, self.to, (x - turn) / (1.0 - turn)) };
        let k = match self.shape {
            Shape::SCurve => k * k * (3.0 - 2.0 * k),
            Shape::Exp => k * k,
            _ => k,
        };
        let v = (a.ln() + (b.ln() - a.ln()) * k).exp();
        if self.stepped { 2f64.powf(v.log2().round()) } else { v }
    }

    /// The smallest size it reaches, in beats.
    pub fn least(&self) -> f64 {
        self.from.min(self.via).min(self.to)
    }

    /// Its `loop_length` lane from the window's start: halvings as holds, a sweep as up to 24 breakpoints.
    pub fn lane(&self, bpm: f64) -> Vec<(f64, f64, Shape)> {
        let start = self.at * 4.0;
        let floor = SHORTEST_LOOP * bpm / 60.0;
        let n = 24;
        let mut out = Vec::with_capacity(n + 2);
        for k in 0..=n {
            let t = self.beats * k as f64 / n as f64;
            let v = self.size(t).max(floor);
            if out.last().is_none_or(|l: &(f64, f64, Shape)| (l.1 - v).abs() > 1e-9) {
                out.push((start + t, v, if self.stepped { Shape::Hold } else { Shape::Exp }));
            }
        }
        out
    }
}

/// A loop move drawn around the priors (cookbook.md R7: rolls over the last 2-4 bars, 1 to 1/8; heard.md:
/// loops 5-20 % of transitions): any start, turn and end size, log-uniform from 8 bars to a 2 ms buzz.
pub fn sample_loop(kind: Kind, bars: f64, stems: bool, keyed: [bool; 2], seed: &mut u64) -> LoopMove {
    let size = |seed: &mut u64| 2f64.powf(f64::from(within(seed, -9.0, 5.0)).round_ties_even());
    let (from, mut to) = (size(seed), size(seed));
    let via = if next(seed) < 0.3 { size(seed) } else { to };
    let release =
        [LoopEnd::Cut, LoopEnd::Drop, LoopEnd::Drop, LoopEnd::Grow, LoopEnd::Brake][(next(seed) * 5.0) as usize % 5];
    if release == LoopEnd::Grow {
        to = from;
    }
    let b = span(seed, 1.0, bars.clamp(1.0, 4.0));
    let ends = matches!(release, LoopEnd::Drop | LoopEnd::Brake) || kind.cut();
    let end = if ends { bars } else { (bars - f64::from(within(seed, 0.0, 2.0)).round()).max(b) };
    let tune = [0, 1].into_iter().filter(|&s| keyed[s]).find(|_| next(seed) < 0.6);
    let stem = (stems && next(seed) < 0.3).then(|| [0u8, 3, 0, 1][(next(seed) * 4.0) as usize % 4]);
    LoopMove {
        next: false,
        at: (end - b).max(0.0),
        beats: b * 4.0,
        from,
        via,
        to,
        shape: shape(seed),
        stepped: next(seed) < 0.5,
        follow: next(seed) < 0.25,
        release,
        tune,
        stem,
        sample: next(seed) < 0.25,
    }
}

/// How well a family suits the pair's genre, about -1 to 1: the share of transitions heard with it in that
/// genre (heard.md: echo and reverb 11-19 % in techno and disco, none in DnB or EDM; filters 37 % in pop and
/// amapiano, 9-10 % in hip-hop and reggaeton; risers 35-53 % in pop, EDM, dubstep; trading 30 % dubstep).
pub fn genre_fit(genre: Option<&str>, f: Family) -> f32 {
    let Some(g) = genre.map(str::to_lowercase) else { return 0.0 };
    // Shares in %: echo/reverb, filter, riser, loop/roll, trade, cut.
    const SHARES: [(&[&str], [f32; 6]); 10] = [
        (&["techno"], [12.0, 19.0, 15.0, 9.0, 9.0, 6.0]),
        (&["house", "deep"], [5.0, 14.0, 15.0, 5.0, 14.0, 11.0]),
        (&["disco", "funk"], [15.0, 25.0, 19.0, 0.0, 6.0, 6.0]),
        (&["drum", "dnb", "jungle"], [3.0, 17.0, 25.0, 8.0, 6.0, 14.0]),
        (&["dubstep", "bass", "trap"], [0.0, 10.0, 35.0, 0.0, 30.0, 10.0]),
        (&["edm", "electro", "festival", "trance"], [0.0, 24.0, 43.0, 5.0, 14.0, 10.0]),
        (&["hip", "rap", "r&b", "open"], [7.0, 10.0, 11.0, 7.0, 11.0, 13.0]),
        (&["pop", "top", "megamix", "80s", "90s"], [5.0, 37.0, 53.0, 5.0, 16.0, 16.0]),
        (&["afro", "amapiano"], [16.0, 37.0, 23.0, 8.0, 12.0, 15.0]),
        (&["reggaeton", "latin", "greek"], [5.0, 13.0, 20.0, 10.0, 5.0, 13.0]),
    ];
    let Some(sh) = SHARES.iter().find(|(w, _)| w.iter().any(|w| g.contains(w))).map(|s| s.1) else { return 0.0 };
    // Against the mean over genres of each, scaled so 20 points either way is one.
    let rel = |k: usize, mean: f32| ((sh[k] - mean) / 20.0).clamp(-1.0, 1.0);
    match f {
        Wash | Delay => rel(0, 7.0),
        Swirl | Motion => rel(1, 20.0),
        Noise | Pitch => rel(2, 26.0),
        Stutter => rel(3, 6.0),
        Chop => rel(4, 12.0),
        Crush | Stop => rel(5, 11.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_effect_is_the_engines() {
        for i in &TABLE {
            assert!(loaded(i) > 0, "{} is not an engine effect", i.name);
            let n = count(i);
            assert!(i.sweep < n && i.wet.is_none_or(|w| w < n), "{}", i.name);
        }
        // The time knobs Flow sets are the engine's: the echo's beat switch spans 1/16 to 4 beats.
        let echo = TABLE.iter().find(|i| i.name == "Filter Echo").map(loaded).unwrap_or(0);
        assert_eq!(beats_value(f64::from(echo), 1.0), Some((0, 4.0 / 6.0)));
        assert!(TABLE.iter().filter(|i| synced(i)).count() > 10);
    }

    #[test]
    fn a_flanger_sweeps_once_over_the_build_into_the_drop() {
        let mut seed = 11;
        let mut n = 0;
        for _ in 0..3000 {
            let m = sample_fx(Kind::LongBlend, 16.0, &mut seed);
            if m.info().name != FLANGER {
                continue;
            }
            n += 1;
            assert!(!m.next && [8.0, 16.0, 32.0].contains(&m.beats) && (m.at * 4.0 + m.beats - 64.0).abs() < 1e-9);
            // The engine's speed knob set to one sweep over the move.
            assert_eq!(beats_value(f64::from(loaded(m.info())), m.beats).map(|b| b.1 as f32), Some(m.params[0].from));
        }
        assert!(n > 30);
        assert!(flanger_genre(Some("Deep House")) > flanger_genre(Some("trance")));
        assert!(flanger_genre(Some("trance")) > flanger_genre(Some("pop")));
    }

    #[test]
    fn drawn_moves_stay_in_their_ranges() {
        let mut seed = 7;
        for kind in Kind::ALL {
            for _ in 0..200 {
                let m = sample_fx(kind, 16.0, &mut seed);
                let i = m.info();
                for (k, p) in m.params.iter().enumerate().take(count(i)) {
                    let (lo, hi) = i.safe[k];
                    let timed = beats_value(f64::from(loaded(i)), 1.0).is_some_and(|t| t.0 == k);
                    assert!(timed || (lo..=hi).contains(&p.from) && (lo..=hi).contains(&p.to), "{} {k}", i.name);
                }
                assert!((0.0..=1.0).contains(&m.wet.to) && m.done() > m.at * 4.0 + m.beats);
                let s = sample_station(kind, 16.0, &mut seed);
                assert!(s.at >= 0.0 && s.at * 4.0 + s.beats <= 64.0 + 1e-9);
                let l = sample_loop(kind, 16.0, true, [true; 2], &mut seed);
                assert!(l.at >= 0.0 && l.at * 4.0 + l.beats <= 64.0 + 1e-9 && l.least() > 0.0);
            }
        }
    }

    #[test]
    fn lanes_sit_on_the_grid_in_order() {
        let mut seed = 3;
        for _ in 0..300 {
            let m = sample_fx(Kind::Fade, 16.0, &mut seed);
            for (_, (pts, _)) in fx_lanes(&m) {
                assert!(pts.len() <= 32 && pts.windows(2).all(|w| w[1].0 >= w[0].0), "{}", m.info().name);
                assert!(pts[0].0 >= m.at * 4.0 - 1e-9);
            }
            let r = rhythm(&mut seed);
            // Without swing or acceleration every step lands on its division.
            let even = Rhythm { swing: 0.0, accel: 0.0, ..r };
            for (t, _, _) in even.steps() {
                assert!((t / even.div - (t / even.div).round()).abs() < 1e-9);
            }
            let l = sample_loop(Kind::RollBuild, 8.0, false, [false; 2], &mut seed);
            let lane = l.lane(128.0);
            assert!(lane.len() <= 32 && lane.windows(2).all(|w| w[1].0 > w[0].0));
            assert!(lane.iter().all(|p| p.1 >= 0.002 * 128.0 / 60.0 - 1e-12));
        }
    }

    #[test]
    fn loop_lengths_sound_as_they_should() {
        assert_eq!(LoopKind::of(16.0, 128.0), LoopKind::Bars);
        assert_eq!(LoopKind::of(4.0, 128.0), LoopKind::Phrase);
        assert_eq!(LoopKind::of(0.5, 128.0), LoopKind::Stutter);
        assert_eq!(LoopKind::of(0.125, 128.0), LoopKind::Roll);
        assert_eq!(LoopKind::of(1.0 / 32.0, 128.0), LoopKind::Glitch);
        assert_eq!(LoopKind::of(1.0 / 128.0, 128.0), LoopKind::Tone);
        // Tuned to A (tonic 9): a 1/256 beat loop at 128 BPM (546 Hz) lands on 440 or 880 Hz.
        let b = tuned(1.0 / 256.0, 128.0, 9);
        assert!(off_key(rate(b, 128.0), 9).abs() < 1e-6, "{}", rate(b, 128.0));
    }

    #[test]
    fn a_used_unit_is_not_taken() {
        assert_eq!(free_slot(&[(0, false), (0, false), (0, false), (0, false)]), Some(1));
        assert_eq!(free_slot(&[(0, false), (3, false), (0, true), (5, true)]), None);
        assert_eq!(free_slot(&[(1, true), (2, true), (0, false), (0, false)]), Some(2));
    }

    #[test]
    fn a_ladder_goes_down_and_back() {
        let r = Rhythm { div: 0.5, steps: 12, swing: 0.0, accel: 0.0, density: [1.0; 2], duty: 0.5, seed: 1 };
        let sizes: Vec<f64> = ladder(&r, 1.0, true).iter().map(|s| s.0).collect();
        assert_eq!(&sizes[..6], &[1.0, 0.5, 0.25, 0.125, 0.25, 0.5]);
        // Far more steps than a lane has points.
        let long = Rhythm { steps: 400, div: 0.25, ..r };
        assert_eq!(long.steps().len(), 400);
    }

    #[test]
    fn stabs_fit_the_key_and_genre() {
        let s = stabs(Some(9));
        assert!(s.len() > 10 && s.iter().filter_map(|x| x.1).all(|o| o.abs() <= 6));
        let horn = Stab::Builtin(4);
        assert!(horn.fit(Some("dancehall"), None) > horn.fit(Some("techno"), None));
    }
}
