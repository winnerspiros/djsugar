//! Flow's effects vocabulary: every musical engine effect and every FX station scene as a move with curves on
//! the deck's beats, and patterns: stabs, chops, stutters and trades between the songs, rendered to step lanes.
//! All drawn around the research priors; the bandit learns when each is fun and when it is too much.

use djsugar_engine::automation::{MAX_POINTS, Shape};

/// A lane's points: beat, value and the shape into it.
pub type LanePoints = Vec<(f64, f64, Shape)>;
use djsugar_engine::{AVAILABLE_EFFECTS, parameter_defaults, parameter_names};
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

/// An engine effect as Flow plays it. Its parameter names and defaults are the engine's manifest; this adds
/// the musical part: the knob that sends it, the one a move sweeps, safe ranges, tail and how rare it is heard.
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
    /// Its first parameter is a time in beats, on the engine's power-of-two switch.
    pub synced: bool,
    /// 0 heard often in sets, 1 rarely (heard.md: effects are used sparingly, reverb and echo outs most).
    pub rare: f32,
    pub meaning: &'static str,
}

const FULL: (f32, f32) = (0.0, 1.0);
const FB: (f32, f32) = (0.0, 0.9);
const RES: (f32, f32) = (0.0, 0.8);

const fn fx(name: &'static str, family: Family, wet: Option<usize>, sweep: usize, tail: f64) -> Info {
    Info { name, family, wet, sweep, safe: [FULL; PARAMS], tail, synced: false, rare: 0.5, meaning: "" }
}

const fn ranged(mut i: Info, k: usize, r: (f32, f32)) -> Info {
    i.safe[k] = r;
    i
}

const fn told(mut i: Info, rare: f32, synced: bool, meaning: &'static str) -> Info {
    i.rare = rare;
    i.synced = synced;
    i.meaning = meaning;
    i
}

use Family::*;

/// The effects Flow plays; the engine's utilities (metronome, loudness, balance, EQs, gains, autotune, key
/// comparison) are not moves. The plain echo is Flow's own echo lanes.
pub const TABLE: [Info; 30] = [
    told(ranged(fx("Reverb", Wash, Some(3), 0, 16.0), 0, FB), 0.1, false, "a wash that carries the song out"),
    told(ranged(fx("Hall", Wash, Some(3), 0, 16.0), 0, FB), 0.2, false, "a big room for a breakdown"),
    told(ranged(fx("Shimmer", Wash, Some(0), 2, 24.0), 1, FB), 0.5, false, "an ambient wash, frozen for a breakdown"),
    told(ranged(fx("Flanger", Swirl, Some(1), 2, 1.0), 3, (0.0, 0.85)), 0.4, true, "a jet sweep on the build"),
    told(ranged(fx("Phaser", Swirl, Some(1), 0, 1.0), 2, (0.0, 0.85)), 0.4, true, "a phase swirl on the build"),
    told(ranged(fx("Sweep", Swirl, None, 0, 0.5), 1, RES), 0.3, false, "a filter swept through the mix"),
    told(
        ranged(ranged(fx("Auto Filter", Swirl, Some(1), 2, 0.5), 3, RES), 5, (0.0, 0.5)),
        0.4,
        true,
        "a filter that moves",
    ),
    told(ranged(ranged(fx("Ladder", Swirl, None, 0, 0.5), 1, RES), 2, (0.0, 0.5)), 0.4, false, "a warm ladder filter"),
    told(ranged(fx("Filter", Swirl, None, 2, 0.25), 1, (0.0, 0.7)), 0.2, false, "a high-pass lift"),
    told(ranged(fx("Spiral", Delay, Some(2), 0, 8.0), 1, FB), 0.5, true, "an echo that spirals up"),
    told(ranged(fx("Filter Echo", Delay, Some(3), 2, 8.0), 1, FB), 0.3, true, "an echo thinning as it repeats"),
    told(ranged(fx("Tape Echo", Delay, Some(3), 2, 8.0), 1, FB), 0.3, true, "a worn tape echo out"),
    told(ranged(fx("Echo Out", Delay, None, 1, 8.0), 1, FB), 0.2, true, "the song cut, its echo left"),
    told(ranged(fx("Bitcrusher", Crush, None, 0, 0.0), 0, (0.2, 1.0)), 0.6, false, "grit on a drop"),
    told(ranged(fx("Drive", Crush, None, 0, 0.0), 0, (0.0, 0.7)), 0.5, false, "the song pushed hot"),
    told(ranged(fx("Compressor", Crush, Some(3), 0, 0.0), 0, (0.0, 0.6)), 0.3, false, "a pump that glues"),
    told(fx("Gate", Chop, Some(1), 0, 0.0), 0.5, true, "the beat chopped on the drop"),
    told(fx("Pump", Chop, Some(1), 0, 0.0), 0.4, true, "a sidechain pump"),
    told(fx("Glitch", Stutter, Some(1), 1, 0.0), 0.7, true, "stutters and skips on a roll"),
    told(fx("Roll", Stutter, None, 0, 0.0), 0.5, true, "a roll of the last beat"),
    told(fx("Rev Roll", Stutter, None, 0, 0.0), 0.7, true, "a reversed roll"),
    told(fx("Tremolo", Motion, Some(1), 0, 0.0), 0.6, true, "a throb in time"),
    told(fx("Autopan", Motion, Some(1), 0, 0.0), 0.6, true, "the song swung side to side"),
    told(fx("Chorus", Motion, Some(1), 1, 0.5), 0.6, false, "a wide shimmer on the next song"),
    told(fx("Tape Stop", Stop, Some(1), 0, 0.0), 0.5, false, "the tape slowing to a stop"),
    told(fx("Brake", Stop, None, 0, 0.0), 0.4, false, "a vinyl brake"),
    told(fx("Backspin", Stop, Some(1), 0, 0.0), 0.5, false, "a spin back to the drop"),
    told(fx("Pitch Shift", Pitch, Some(1), 0, 0.5), 0.7, false, "a pitch riser"),
    told(ranged(fx("Noise", Noise, Some(0), 1, 0.5), 2, RES), 0.4, false, "a noise sweep up the build"),
    told(ranged(fx("White Noise", Noise, Some(0), 1, 0.5), 2, RES), 0.5, false, "a white noise riser"),
];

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

    pub fn moves(&self) -> bool {
        (self.to - self.from).abs() > 1e-3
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
/// roll), each played with a chance rising from `density[0]` to `density[1]`, held for `duty` of the step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rhythm {
    pub div: f64,
    pub steps: u8,
    pub swing: f32,
    pub accel: f32,
    pub density: [f32; 2],
    pub duty: f32,
    pub seed: u32,
}

/// The shortest step, a sixteenth of a beat.
const SHORTEST: f64 = 1.0 / 16.0;
/// Steps a lane holds beside the move around it.
pub const MOST_STEPS: usize = MAX_POINTS - 8;

impl Rhythm {
    /// Its steps from the start: (beat, length, played).
    pub fn steps(&self) -> Vec<(f64, f64, bool)> {
        let (mut t, mut len) = (0.0, self.div.max(SHORTEST));
        let n = usize::from(self.steps).min(MOST_STEPS);
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let u = n.saturating_sub(1).max(1) as f32;
            let chance = self.density[0] + (self.density[1] - self.density[0]) * i as f32 / u;
            let h = (u64::from(self.seed) ^ (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)).wrapping_mul(0xff51_afd7);
            let roll = ((h >> 40) & 0xffff) as f32 / 65536.0;
            let late = if i % 2 == 1 { f64::from(self.swing) * len * 0.5 } else { 0.0 };
            out.push((t + late, len, i == 0 || roll < chance));
            t += len;
            len = (len * (1.0 - f64::from(self.accel))).max(SHORTEST);
        }
        out
    }

    pub fn beats(&self) -> f64 {
        self.steps().last().map_or(0.0, |&(t, l, _)| t + l)
    }

    pub fn played(&self) -> usize {
        self.steps().iter().filter(|s| s.2).count()
    }

    /// The share of its steps played.
    pub fn density(&self) -> f32 {
        self.played() as f32 / f32::from(self.steps.max(1))
    }
}

/// What a pattern plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Stabs of a loaded sampler pad.
    Pad,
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

/// Whether a pattern trades on `key`.
fn on(p: &Pattern, key: Key) -> bool {
    match (p.target, key) {
        (Target::Fader, Key::Fade) => true,
        (Target::Eq(b), Key::Eq(_, k)) | (Target::Stem(b), Key::Stem(_, k)) => b == k,
        _ => false,
    }
}

/// A traded control's lane, in beats from the window's start: the move around the pattern from `base` (by
/// bar), and inside it the side heard flipping on each played step, at `heard` for this side, else `quiet`.
pub fn traded(
    plan: &Plan,
    key: Key,
    bar: f64,
    base: &dyn Fn(f64) -> f64,
    heard: f64,
    quiet: f64,
) -> Option<LanePoints> {
    let p = plan.pattern.filter(|p| on(p, key))?;
    let steps = p.rhythm.steps();
    let (start, end) = (p.at * 4.0, p.at * 4.0 + p.rhythm.beats());
    if end <= bar * 4.0 {
        return None;
    }
    let mut out = Vec::with_capacity(MAX_POINTS);
    if start > bar * 4.0 {
        out.extend(super::lane(base, bar, start / 4.0, 3).into_iter().map(|(x, v)| (x * 4.0, v, Shape::Linear)));
    }
    let mut side = 1usize;
    for (t, _, played) in steps {
        if played {
            side ^= 1;
        }
        let at = start + t;
        if at >= bar * 4.0 {
            out.push((at, if side == key.side() { heard } else { quiet }, Shape::Hold));
        }
    }
    let after = (end / 4.0).max(bar);
    let rest = MAX_POINTS.saturating_sub(out.len()).clamp(2, 4);
    out.extend(
        super::lane(base, after, plan.bars.max(after), rest).into_iter().map(|(x, v)| (x * 4.0, v, Shape::Hold)),
    );
    Some(out)
}

/// Hits of a rhythm as a button's lane from beat `start`: pressed on each played step, let go after `duty`.
pub fn presses(r: &Rhythm, start: f64) -> Vec<(f64, f64, Shape)> {
    let steps = r.steps();
    let mut out = Vec::with_capacity(MAX_POINTS);
    for (i, &(t, len, played)) in steps.iter().enumerate() {
        // Let go before the next step, swung or not.
        let room = steps.get(i + 1).map_or(len, |n| n.0 - t) - SHORTEST * 0.25;
        if played && out.len() + 2 <= MAX_POINTS {
            let held = (len * f64::from(r.duty)).min(room).max(SHORTEST * 0.25);
            out.push((start + t, 1.0, Shape::Hold));
            out.push((start + t + held, 0.0, Shape::Hold));
        }
    }
    out
}

/// A roll ladder's sizes: each played step steps the size down, then back up, `base` beats at the top.
pub fn ladder(r: &Rhythm, base: f64, back: bool) -> Vec<(f64, f64, f64)> {
    let mut out = Vec::new();
    let mut k = 0i32;
    let mut down = true;
    for (t, len, played) in r.steps() {
        if !played {
            continue;
        }
        let size = base * 0.5f64.powi(k);
        out.push((size, t, t + len * f64::from(r.duty)));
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

/// An effect move's lanes from the window's start: (parameter index or `None` for the switch, points).
/// The send rises and, on the next song, falls after; a chop gates the send, or the switch with none.
pub fn fx_lanes(m: &FxMove) -> Vec<(Option<usize>, LanePoints)> {
    let i = m.info();
    let (start, end) = (m.at * 4.0, m.at * 4.0 + m.beats);
    let mut out = Vec::new();
    for (k, s) in m.params.iter().enumerate().take(count(i)) {
        if s.moves() && Some(k) != i.wet {
            out.push((Some(k), course(*s, start, m.beats).to_vec()));
        }
    }
    let gated = |r: &Rhythm, hi: f64| {
        let mut pts = vec![(start, 0.0, Shape::Hold)];
        pts.extend(presses(r, start).into_iter().filter(|p| p.0 < end).map(|(t, v, s)| (t, v * hi, s)));
        pts.push((end, 0.0, Shape::Hold));
        pts
    };
    if let Some(w) = i.wet {
        let mut pts = match &m.chop {
            Some(r) => gated(r, f64::from(m.wet.to.max(m.wet.from))),
            None => course(m.wet, start, m.beats).to_vec(),
        };
        if m.next {
            pts.push((end + FALL, 0.0, Shape::SCurve));
        }
        out.push((Some(w), pts));
    }
    let mut switch = match (&m.chop, i.wet) {
        (Some(r), None) => gated(r, 1.0),
        _ => vec![(start, 1.0, Shape::Hold)],
    };
    switch.push((m.done() - 1.0, 0.0, Shape::Hold));
    out.push((None, switch));
    out
}

/// How hot a move leaves the deck: the share of its pregain to take off for headroom, by send.
pub fn headroom(m: &FxMove) -> f32 {
    let w = m.wet.to.max(m.wet.from).clamp(0.0, 1.0);
    match m.info().family {
        Wash | Delay | Noise => 0.25 * w,
        Crush => 0.3,
        _ => 0.0,
    }
}

/// A free slot of a unit for Flow's move: never the first (the pads' and echo's), never one with an effect
/// in or on, so a unit the DJ uses is not taken.
pub fn free_slot(slots: &[(u8, bool)]) -> Option<usize> {
    (1..slots.len()).find(|&s| slots[s].0 == 0 && !slots[s].1)
}

/// The family heard now and how much, `bar` bars into the window, for the video.
pub fn heard(p: &Plan, bar: f64) -> Option<(Family, f32)> {
    let beat = bar * 4.0;
    let inside = |at: f64, beats: f64| beat >= at * 4.0 && beat < at * 4.0 + beats;
    if let Some(m) = p.fx.filter(|m| inside(m.at, m.beats)) {
        let t = ((beat - m.at * 4.0) / m.beats.max(SHORTEST)) as f32;
        return Some((m.info().family, m.wet.from + (m.wet.to - m.wet.from) * t.clamp(0.0, 1.0)));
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

/// Where in the window a family is played, by bar and beats, and on which song: a wash or delay at the end
/// of the first, a sweep, noise or riser over its build, a crush or chop on the next song's drop, a stop
/// as the first ends, motion across.
fn placed(f: Family, kind: Kind, bars: f64, seed: &mut u64) -> (bool, f64, f64) {
    let span = |seed: &mut u64, lo: f64, hi: f64| (lo + (hi - lo) * f64::from(next(seed))).round().max(1.0);
    match f {
        Wash | Delay => {
            let b = span(seed, 2.0, (bars * 0.5).max(2.0));
            (false, (bars - b).max(0.0), b * 4.0)
        }
        Swirl | Noise | Pitch => {
            let b = span(seed, 2.0, bars.clamp(2.0, 16.0));
            (next(seed) < 0.2, (bars - b).max(0.0), b * 4.0)
        }
        Crush | Chop => (true, bars, 4.0 * span(seed, 1.0, 2.0)),
        Stop => {
            let beats = f64::from(1u8 << (next(seed) * 3.0) as u8);
            (false, (bars - beats / 4.0).max(0.0), beats)
        }
        Stutter => {
            let beats = if kind == Kind::RollBuild { 4.0 } else { f64::from(1u8 << (next(seed) * 3.0) as u8) };
            (false, (bars - beats / 4.0).max(0.0), beats)
        }
        Motion => {
            let next_song = next(seed) < 0.5;
            (next_song, 0.0, (bars * 4.0).max(4.0))
        }
    }
}

/// An effect move for a plan, any listed effect, its curves drawn around the manifest's defaults.
pub fn sample_fx(kind: Kind, bars: f64, seed: &mut u64) -> FxMove {
    let effect = ((next(seed) * TABLE.len() as f32) as usize).min(TABLE.len() - 1);
    let i = &TABLE[effect];
    let defaults = parameter_defaults(f64::from(loaded(i)));
    let (next_song, at, beats) = placed(i.family, kind, bars, seed);
    let mut params = [Sweep::hold(0.0); PARAMS];
    for (k, p) in params.iter_mut().enumerate().take(count(i)) {
        let d = defaults.get(k).map_or(0.5, |&d| d as f32).clamp(i.safe[k].0, i.safe[k].1);
        *p = Sweep::hold(d);
    }
    let r = i.safe[i.sweep];
    let from = around(seed, params[i.sweep].from, 0.15, r);
    // Most moves open up as they go; a stop, crush or a fall the other way.
    let dir = if matches!(i.family, Stop | Crush) || next(seed) < 0.25 { -1.0 } else { 1.0 };
    params[i.sweep] = Sweep { from, to: (from + dir * within(seed, 0.15, 0.6)).clamp(r.0, r.1), shape: shape(seed) };
    if i.synced {
        // On the engine's beat switch: 1/16 to 4 beats as sixths.
        let q = |v: f32| (v * 6.0).round() / 6.0;
        params[0] = Sweep { from: q(params[0].from), to: q(params[0].to), ..params[0] };
    }
    if i.name == "Shimmer" && next(seed) < 0.4 {
        params[5] = Sweep { from: 0.0, to: 1.0, shape: Shape::Hold };
    }
    let peak = within(seed, 0.3, 0.85);
    let wet = match i.family {
        Crush | Chop | Stop | Stutter => Sweep::hold(peak.max(0.6)),
        _ => Sweep { from: within(seed, 0.0, 0.2), to: peak, shape: shape(seed) },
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
    let dial = Sweep { from: within(seed, 0.0, 0.3), to: within(seed, 0.5, 0.9), shape: shape(seed) };
    let release =
        (kind.cut() && next(seed) < 0.4).then(|| if next(seed) < 0.7 { Release::Echo } else { Release::Brake });
    // A release takes the whole mix: it lets go a bar before the next song comes in.
    let end = if release.is_some() { bars - 1.0 } else { bars };
    StationMove { scene, at: (end - b).max(0.0), beats: b.min(end.max(1.0)) * 4.0, x, y, dial, release }
}

/// A rhythm drawn around the priors: eighths and sixteenths most, triplets, bars for ping-pong phrases.
pub fn rhythm(seed: &mut u64) -> Rhythm {
    const DIVS: [f64; 8] = [0.5, 0.25, 1.0, 1.0 / 3.0, 1.0 / 6.0, 2.0, 4.0, 8.0];
    let div = DIVS[((next(seed) * next(seed)) * DIVS.len() as f32) as usize % DIVS.len()];
    let accel = if next(seed) < 0.35 { within(seed, 0.1, 0.5) } else { 0.0 };
    let lo = within(seed, 0.4, 1.0);
    Rhythm {
        div,
        steps: (2.0 + next(seed) * 14.0) as u8,
        swing: if next(seed) < 0.3 { within(seed, 0.0, 0.3) } else { 0.0 },
        accel,
        density: [lo, (lo + within(seed, -0.2, 0.4)).clamp(0.2, 1.0)],
        duty: within(seed, 0.3, 0.9),
        seed: (next(seed) * 65536.0) as u32,
    }
}

/// A pattern for a plan, any target, ending on the window's end or on a bar inside it.
pub fn sample_pattern(bars: f64, stems: bool, seed: &mut u64) -> Pattern {
    let pick = (next(seed) * 9.0) as u8;
    let target = match pick {
        0 => Target::Pad,
        1 => Target::Loop { ladder: false },
        2 => Target::Loop { ladder: true },
        3 | 4 => Target::Eq((next(seed) * 3.0) as u8 % 3),
        5 if stems => Target::Stem((next(seed) * 4.0) as u8 % 4),
        5 | 6 => Target::Fader,
        7 => Target::Cue,
        _ => Target::Fader,
    };
    let rhythm = rhythm(seed);
    let len = rhythm.beats() / 4.0;
    let end = if next(seed) < 0.6 { bars } else { (bars * f64::from(within(seed, 0.3, 1.0))).round() };
    Pattern { rhythm, target, at: (end - len).max(0.0) }
}

/// How well a family suits the pair's genre, -1 to 1, from the research's genre notes.
pub fn genre_fit(genre: Option<&str>, f: Family) -> f32 {
    let Some(g) = genre.map(str::to_lowercase) else { return 0.0 };
    let has = |words: &[&str]| words.iter().any(|w| g.contains(w));
    let four = has(&["techno", "house", "disco", "trance"]);
    let bass = has(&["dubstep", "drum", "dnb", "trap", "edm", "electro", "bass"]);
    let calm = has(&["ambient", "chill", "downtempo", "lofi", "lo-fi"]);
    let hop = has(&["hip", "rap", "r&b"]);
    match f {
        Wash => f32::from(u8::from(four || calm)) * 0.8 - f32::from(u8::from(hop)) * 0.3,
        Delay => f32::from(u8::from(four)) * 0.8 + f32::from(u8::from(calm)) * 0.3,
        Swirl | Noise => f32::from(u8::from(four || bass)) * 0.5 - f32::from(u8::from(calm)) * 0.3,
        Crush | Chop | Stutter | Pitch => f32::from(u8::from(bass)) * 0.7 - f32::from(u8::from(calm)) * 0.6,
        Stop => f32::from(u8::from(hop || bass)) * 0.6,
        Motion => f32::from(u8::from(calm || four)) * 0.4,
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
                    assert!((lo..=hi).contains(&p.from) && (lo..=hi).contains(&p.to), "{} {k}", i.name);
                }
                assert!((0.0..=1.0).contains(&m.wet.to) && m.done() > m.at * 4.0 + m.beats);
                let s = sample_station(kind, 16.0, &mut seed);
                assert!(s.at >= 0.0 && s.at * 4.0 + s.beats <= 64.0 + 1e-9);
            }
        }
    }

    #[test]
    fn lanes_sit_on_the_grid_in_order() {
        let mut seed = 3;
        for _ in 0..300 {
            let m = sample_fx(Kind::Fade, 16.0, &mut seed);
            for (_, pts) in fx_lanes(&m) {
                assert!(pts.len() <= MAX_POINTS && pts.windows(2).all(|w| w[1].0 >= w[0].0), "{}", m.info().name);
                assert!(pts[0].0 >= m.at * 4.0 - 1e-9);
            }
            let r = rhythm(&mut seed);
            let p = presses(&r, 8.0);
            assert!(p.len() <= MAX_POINTS && p.windows(2).all(|w| w[1].0 > w[0].0));
            // Without swing or acceleration every press lands on its division.
            let even = Rhythm { swing: 0.0, accel: 0.0, ..r };
            for (t, _, _) in even.steps() {
                assert!((t / even.div - (t / even.div).round()).abs() < 1e-9);
            }
        }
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
        assert!(r.steps().len() <= MOST_STEPS);
    }
}
