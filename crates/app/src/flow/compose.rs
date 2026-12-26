//! Flow's composition layer. A transition is a program: the plan's base mix (fader, EQ and stem curves, its
//! loop, pad part, effect, scene, pattern and one-shot) with layers on top, each a move on one deck's grid with
//! its own start and length, so moves overlap, chain or answer each other between the decks.

use std::time::Duration;

use djsugar_engine::scratch::techniques;

use super::fx::{Family, FxMove, LoopKind, LoopMove, Pattern, Target};
use super::{Act, Aura, Kind, Plan};

/// Layers a program carries beyond the plan's own moves, kept small for the engine's slots and a phone's CPU.
pub const MAX_EXTRA: usize = 4;
/// Effects one deck's pad unit takes at once (its first slot is the deck's own).
pub const FX_PER_DECK: usize = 2;

pub type Layers = [Option<Layer>; MAX_EXTRA];

/// A move a layer plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    Fx(FxMove),
    /// A stab, cue juggle or roll pattern; trades stay with the plan's own pattern.
    Pattern(Pattern),
    /// A loop sized by a lane, bars down to a buzz and back.
    Loop(LoopMove),
    /// A one-shot at a bar of the window.
    Act(f64, Act),
}

/// One layer: a move on the first song's deck (side 0) or the next one's (side 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub side: u8,
    pub mv: Move,
}

impl Layer {
    /// Its start and end in beats from the window's start.
    pub fn span(&self) -> (f64, f64) {
        match self.mv {
            Move::Fx(m) => (m.at * 4.0, m.at * 4.0 + m.beats),
            Move::Pattern(q) => (q.at * 4.0, q.at * 4.0 + q.rhythm.beats()),
            Move::Loop(l) => (l.at * 4.0, l.at * 4.0 + l.beats),
            Move::Act(at, a) => (at * 4.0, at * 4.0 + act_beats(a)),
        }
    }

    fn what(&self) -> What {
        match self.mv {
            Move::Fx(m) => What::Fx(m.info().family),
            Move::Pattern(q) => pattern_what(q),
            Move::Loop(_) => What::Loop,
            Move::Act(_, Act::Scratch(_)) => What::Scratch,
            Move::Act(..) => What::Stop,
        }
    }

    fn name(&self) -> String {
        match self.mv {
            Move::Fx(m) => m.info().name.to_owned(),
            Move::Pattern(q) => target_name(q.target).to_owned(),
            Move::Loop(l) => format!("{:?} loop", LoopKind::of(l.least(), 120.0)).to_lowercase(),
            Move::Act(_, Act::Scratch(s)) => {
                techniques::NAMES.get(usize::from(s.tech)).copied().unwrap_or("scratch").to_owned()
            }
            Move::Act(_, Act::Brake(_)) => "brake".to_owned(),
            Move::Act(_, Act::Spin(_)) => "spinback".to_owned(),
        }
    }
}

fn act_beats(a: Act) -> f64 {
    match a {
        Act::Scratch(s) => f64::from(s.beats),
        Act::Brake(s) | Act::Spin(s) => f64::from(s).max(1.0),
    }
}

fn target_name(t: Target) -> &'static str {
    match t {
        Target::Pad(_) => "stabs",
        Target::Loop { ladder: true } => "roll ladder",
        Target::Loop { .. } => "roll",
        Target::Cue => "cue juggle",
        Target::Eq(_) | Target::Stem(_) | Target::Fader => "trade",
    }
}

/// What a layer takes and sounds like, for its conflicts and how it sits with the others.
#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Fx(Family),
    Station(Family),
    Trade,
    Pad,
    Cue,
    Roll,
    Scratch,
    Stop,
    Loop,
    PadPart(super::pads::Use),
}

impl What {
    /// Moving the deck's playhead: one at a time on a deck.
    fn playhead(self) -> bool {
        matches!(self, Self::Roll | Self::Scratch | Self::Stop | Self::Loop | Self::Cue)
    }

    /// The part of the sound it fills: 0 tails, 1 the spectrum, 2 time, 3 the sampler, 4 the controls.
    fn space(self) -> u8 {
        match self {
            Self::Fx(f) | Self::Station(f) => match f {
                Family::Wash | Family::Delay => 0,
                Family::Swirl | Family::Noise | Family::Pitch | Family::Motion => 1,
                Family::Crush | Family::Chop | Family::Stutter | Family::Stop => 2,
            },
            Self::Roll | Self::Scratch | Self::Stop | Self::Loop | Self::Cue => 2,
            Self::Pad | Self::PadPart(_) => 3,
            Self::Trade => 4,
        }
    }

    fn family(self) -> Option<Family> {
        match self {
            Self::Fx(f) | Self::Station(f) => Some(f),
            _ => None,
        }
    }
}

fn pattern_what(q: Pattern) -> What {
    match q.target {
        Target::Pad(_) => What::Pad,
        Target::Cue => What::Cue,
        Target::Loop { .. } => What::Roll,
        Target::Eq(_) | Target::Stem(_) | Target::Fader => What::Trade,
    }
}

/// A move of the program in beats from the window's start; `extra` for the layers beyond the plan's own.
#[derive(Clone, Copy, Debug)]
struct Span {
    side: u8,
    from: f64,
    to: f64,
    what: What,
    extra: bool,
}

/// Every move of the program, the plan's own first.
fn spans(p: &Plan) -> Vec<Span> {
    let window = p.bars * 4.0;
    let mut out = Vec::new();
    let mut put = |side: u8, from: f64, to: f64, what: What, extra: bool| {
        out.push(Span { side, from, to: to.max(from + 0.25), what, extra });
    };
    if let Some(m) = p.fx {
        put(u8::from(m.next), m.at * 4.0, m.at * 4.0 + m.beats, What::Fx(m.info().family), false);
    }
    if let Some(s) = p.station {
        put(0, s.at * 4.0, s.at * 4.0 + s.beats, What::Station(super::fx::scene_family(s.scene)), false);
    }
    if let Some(q) = p.pattern {
        put(0, q.at * 4.0, q.at * 4.0 + q.rhythm.beats(), pattern_what(q), false);
    }
    if let Some((at, a)) = p.trigger {
        let what = if matches!(a, Act::Scratch(_)) { What::Scratch } else { What::Stop };
        let to = if what == What::Stop { window.max(at * 4.0 + 1.0) } else { at * 4.0 + act_beats(a) };
        put(0, at * 4.0, to, what, false);
    }
    if p.looped.is_some() {
        put(0, 0.0, window, What::Loop, false);
    }
    if let Some((u, _)) = p.pad {
        put(0, 0.0, window, What::PadPart(u), false);
    }
    for l in p.layers.iter().flatten() {
        let (from, to) = l.span();
        put(l.side, from, to, l.what(), true);
    }
    out
}

/// A move of the program as the curve lanes count it, in beats from the window's start.
#[derive(Clone, Copy, Debug)]
pub struct Use {
    pub side: u8,
    pub from: f64,
    pub to: f64,
    /// 0 tails, 1 the spectrum, 2 time, 3 the sampler, 4 the controls.
    pub space: u8,
    pub fx: bool,
    pub playhead: bool,
    pub pad: bool,
    pub scratch: bool,
    pub station: bool,
}

/// Every move of the program, for its lanes.
pub fn uses(p: &Plan) -> Vec<Use> {
    spans(p)
        .into_iter()
        .map(|s| Use {
            side: s.side,
            from: s.from,
            to: s.to,
            space: s.what.space(),
            fx: matches!(s.what, What::Fx(_)),
            playhead: s.what.playhead(),
            pad: matches!(s.what, What::Pad | What::PadPart(_)),
            scratch: s.what == What::Scratch,
            station: matches!(s.what, What::Station(_)),
        })
        .collect()
}

fn overlap(x: &Span, y: &Span) -> f64 {
    (x.to.min(y.to) - x.from.max(y.from)).max(0.0)
}

/// Whether the program's moves fit the engine and the grid: each layer on a beat inside the window, one move of
/// a deck's playhead at a time, at most [`FX_PER_DECK`] effects a deck and never two of a family at once, one
/// user of the sampler pads, trades and scenes only as the plan's own.
pub fn fits(p: &Plan) -> bool {
    let window = p.bars * 4.0;
    for l in p.layers.iter().flatten() {
        let (from, to) = l.span();
        let on_grid = ((from * 4.0).round() - from * 4.0).abs() < 1e-6;
        if !on_grid || from < -1e-9 || from > window + 1e-9 || to <= from || l.side > 1 {
            return false;
        }
        match l.mv {
            Move::Pattern(q) if q.target.trades() => return false,
            Move::Act(_, Act::Brake(_) | Act::Spin(_)) => return false,
            Move::Fx(m) if m.next != (l.side == 1) => return false,
            Move::Loop(m) if m.next != (l.side == 1) => return false,
            _ => {}
        }
    }
    let s = spans(p);
    for side in 0..2u8 {
        if s.iter().filter(|x| x.side == side && matches!(x.what, What::Fx(_))).count() > FX_PER_DECK {
            return false;
        }
    }
    let pads = s.iter().filter(|x| matches!(x.what, What::Pad | What::PadPart(_))).count();
    if pads > 1 {
        return false;
    }
    for (i, x) in s.iter().enumerate() {
        for y in &s[i + 1..] {
            if x.side != y.side || overlap(x, y) <= 0.0 {
                continue;
            }
            let both_fx = x.what.family().is_some() && x.what.family() == y.what.family();
            if (x.what.playhead() && y.what.playhead()) || both_fx {
                return false;
            }
        }
    }
    true
}

/// The plan with one more layer, None when it is full.
pub fn with(p: &Plan, l: Layer) -> Option<Plan> {
    let mut q = *p;
    *q.layers.iter_mut().find(|s| s.is_none())? = Some(l);
    Some(q)
}

/// The plan as only one extra layer's effect or pattern, for the executor and the per-move features.
pub fn view(p: &Plan, l: &Layer) -> Option<Plan> {
    let bare = Plan {
        fx: None,
        station: None,
        pattern: None,
        trigger: None,
        layers: [None; MAX_EXTRA],
        loop_move: None,
        ..*p
    };
    match l.mv {
        Move::Fx(m) => Some(Plan { fx: Some(m), ..bare }),
        Move::Pattern(q) => Some(Plan { pattern: Some(q), ..bare }),
        Move::Loop(l) => Some(Plan { loop_move: Some(l), ..bare }),
        Move::Act(..) => None,
    }
}

/// Features of how the program's moves sit together, beside each move's own (named in the scorer).
pub const IX_NF: usize = 10;
/// The interaction features: how many moves, how many at once, masking on one deck's band, pairs that suit
/// each other, chains and call and response, layers over singing, on phrase lines, and busyness against the
/// room's energy (0 to 1).
pub fn interaction(a: &Aura, b: &Aura, p: &Plan, room: f32) -> [f32; IX_NF] {
    let s = spans(p);
    let window = (p.bars * 4.0).max(1.0);
    let mut x = [0.0; IX_NF];
    x[0] = (s.len() as f32 - 2.0).max(0.0);
    let end = s.iter().map(|v| v.to).fold(window, f64::max);
    let peak = (0..end.ceil() as usize)
        .map(|t| s.iter().filter(|v| v.from <= t as f64 + 0.5 && v.to > t as f64 + 0.5).count())
        .max()
        .unwrap_or(0);
    x[1] = (peak as f32 - 2.0).max(0.0) / 2.0;
    let kind_is = |k: &[Kind]| k.contains(&p.kind);
    let filtering = kind_is(&[Kind::FilterExit]);
    let echoing = kind_is(&[Kind::EchoOut]);
    let drums = kind_is(&[Kind::DrumBridge, Kind::LoopBridge]);
    for (i, u) in s.iter().enumerate() {
        for v in &s[i + 1..] {
            let o = overlap(u, v);
            if u.side == v.side && o > 0.0 && u.what.space() == v.what.space() {
                x[2] += (o / (u.to - u.from).min(v.to - v.from).max(0.25)) as f32;
            }
            let (first, second) = if u.from <= v.from { (u, v) } else { (v, u) };
            let gap = second.from - first.to;
            if u.side == v.side && (-0.5..=2.0).contains(&gap) && o <= 0.5 {
                x[4] += 1.0;
            }
            if u.side != v.side && (-1.0..=4.0).contains(&gap) {
                x[5] += 1.0;
            }
            x[3] += complement(u.what, v.what, o > 0.0 || (0.0..=2.0).contains(&gap));
        }
    }
    // The plan's family pairs with a layer too: a filter exit with an echo, a bridge with a scratch over it.
    for v in s.iter().filter(|v| v.extra) {
        let f = v.what.family();
        if (filtering && f == Some(Family::Delay)) || (echoing && f == Some(Family::Swirl)) {
            x[3] += 1.0;
        }
        if drums && matches!(v.what, What::Scratch | What::Roll) {
            x[3] += 1.0;
        }
        let (song, at) = if v.side == 0 { (a, p.out_at) } else { (b, p.in_at) };
        if matches!(v.what.space(), 1 | 2) {
            x[6] += song.vocals(at + v.from / 4.0 * song.bar, ((v.to - v.from) / 4.0).max(1.0)).0;
        }
        let on_line = (v.from / 4.0).rem_euclid(4.0) < 1e-6 || (v.to - window).abs() < 0.26;
        x[7] += if on_line { 1.0 } else { -0.5 };
    }
    x[3] *= 0.5;
    let busy = (s.iter().map(|v| (v.to - v.from).min(window)).sum::<f64>() / window) as f32;
    x[8] = busy.min(3.0) * (room.clamp(0.0, 1.0) * 2.0 - 1.0);
    x[9] = busy.min(3.0);
    x
}

/// Pairs that work together (`near`: overlapping or one right after the other): a filter or sweep into an
/// echo, a roll or loop under a riser or noise, a scratch over a roll or loop, a wash then a crush or chop.
fn complement(u: What, v: What, near: bool) -> f32 {
    if !near {
        return 0.0;
    }
    let pair = |x: What, y: What| {
        let (fx, fy) = (x.family(), y.family());
        (fx == Some(Family::Swirl) && fy == Some(Family::Delay))
            || (matches!(x, What::Roll | What::Loop)
                && (fy == Some(Family::Noise) || matches!(y, What::PadPart(super::pads::Use::Riser))))
            || (x == What::Scratch && matches!(y, What::Roll | What::Loop))
            || (fx == Some(Family::Wash) && matches!(fy, Some(Family::Crush | Family::Chop)))
    };
    f32::from(u8::from(pair(u, v) || pair(v, u)))
}

/// How long and how much the search may take; it stops at whichever comes first.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub evals: usize,
    pub time: Duration,
}

impl Budget {
    /// Well under a frame of a phone core: the search also stops at its evaluation count, so a slow phone does
    /// fewer and a fast one never more.
    pub const PHONE: Self = Self { evals: 240, time: Duration::from_millis(15) };
}

/// Beam width, layers tried per program and depth, and mutations of the best few.
const WIDTH: usize = 4;
const TRIES: usize = 4;
const MUTATIONS: usize = 6;

/// Composes programs from the best plans (`beams`, each with the score offset its features leave out): a beam
/// over layers kept where they raise the score, mutations of the best (shifted, resized, other deck, dropped)
/// and crossover of the best two. Every program scored, best first.
pub fn search(
    beams: &[(f32, Plan)],
    mut propose: impl FnMut(&Plan, &mut u64) -> Option<Layer>,
    mut score: impl FnMut(&Plan) -> f32,
    budget: Budget,
    seed: &mut u64,
) -> Vec<(f32, Plan)> {
    let start = crate::clock::now();
    let mut evals = 0usize;
    let over = |evals: &mut usize| {
        *evals += 1;
        *evals > budget.evals || crate::clock::elapsed(start) >= budget.time
    };
    // Each entry: score, the offset it carries, the program.
    let mut pool: Vec<(f32, f32, Plan)> = beams.iter().map(|&(off, p)| (score(&p) + off, off, p)).collect();
    let mut frontier = pool.clone();
    'beam: for _ in 0..MAX_EXTRA {
        let mut children = Vec::new();
        for &(s, off, p) in &frontier {
            for _ in 0..TRIES {
                if over(&mut evals) {
                    pool.extend(children.iter().copied());
                    break 'beam;
                }
                let Some(q) = propose(&p, seed).and_then(|l| with(&p, l)).filter(fits) else { continue };
                let t = score(&q) + off;
                if t > s {
                    children.push((t, off, q));
                }
            }
        }
        if children.is_empty() {
            break;
        }
        children.sort_by(|x, y| y.0.total_cmp(&x.0));
        children.truncate(WIDTH);
        pool.extend(children.iter().copied());
        frontier = children;
    }
    pool.sort_by(|x, y| y.0.total_cmp(&x.0));
    let mut found = Vec::new();
    'mutate: for &(s, off, p) in pool.iter().take(3) {
        for _ in 0..MUTATIONS {
            let Some(q) = mutate(&p, seed).filter(fits) else { continue };
            if over(&mut evals) {
                break 'mutate;
            }
            let t = score(&q) + off;
            if t > s {
                found.push((t, off, q));
            }
        }
    }
    // Crossover: the best program's base with the next one's layers, and the other way round.
    if pool.len() >= 2 {
        let (x, y) = (pool[0], pool[1]);
        for (base, donor) in [(x, y), (y, x)] {
            let mut q = base.2;
            for l in donor.2.layers.iter().flatten() {
                if let Some(r) = with(&q, *l).filter(fits) {
                    q = r;
                }
            }
            if q != base.2 && !over(&mut evals) {
                found.push((score(&q) + base.1, base.1, q));
            }
        }
    }
    pool.extend(found);
    pool.sort_by(|x, y| y.0.total_cmp(&x.0));
    pool.into_iter().map(|(s, _, p)| (s, p)).collect()
}

/// One layer shifted a bar, resized, moved to the other deck or dropped, kept on the window's beats.
fn mutate(p: &Plan, seed: &mut u64) -> Option<Plan> {
    let n = p.layers.iter().flatten().count();
    if n == 0 {
        return None;
    }
    let pick = ((super::next(seed) * n as f32) as usize).min(n - 1);
    let slot = p.layers.iter().enumerate().filter(|(_, l)| l.is_some()).nth(pick)?.0;
    let mut q = *p;
    let mut l = q.layers[slot]?;
    let shift = if super::next(seed) < 0.5 { -1.0 } else { 1.0 };
    let place = |at: f64| (at + shift).clamp(0.0, p.bars.max(0.0)).floor();
    match (super::next(seed) * 4.0) as u8 {
        0 => match &mut l.mv {
            Move::Fx(m) => m.at = place(m.at),
            Move::Pattern(r) => r.at = place(r.at),
            Move::Loop(r) => r.at = place(r.at),
            Move::Act(at, _) => *at = place(*at),
        },
        1 => match &mut l.mv {
            Move::Fx(m) => m.beats = (m.beats * if shift > 0.0 { 2.0 } else { 0.5 }).clamp(1.0, 32.0),
            _ => return None,
        },
        2 => {
            l.side = 1 - l.side.min(1);
            match &mut l.mv {
                Move::Fx(m) => m.next = l.side == 1,
                Move::Loop(m) => m.next = l.side == 1,
                _ => {}
            }
        }
        _ => {
            q.layers[slot] = None;
            return Some(q);
        }
    }
    q.layers[slot] = Some(l);
    Some(q)
}

/// Looks the video combines at once.
pub const LOOKS: usize = 3;

/// Every effect family heard now, the plan's own then its layers', so the video combines their looks.
pub fn heard(p: &Plan, bar: f64) -> [Option<(Family, f32)>; LOOKS] {
    let mut out = [None; LOOKS];
    let more = p.layers.iter().flatten().filter_map(|l| view(p, l)).filter_map(|v| super::fx::heard(&v, bar));
    for (o, h) in out.iter_mut().zip(super::fx::heard(p, bar).into_iter().chain(more)) {
        *o = Some(h);
    }
    out
}

/// The program in a line for the log: the family and window, then each layer with its deck, bar and beats.
pub fn describe(p: &Plan) -> String {
    let mut out = format!("{} {}b", p.kind.name(), p.bars);
    for l in p.layers.iter().flatten() {
        let (from, to) = l.span();
        let deck = if l.side == 0 { 'A' } else { 'B' };
        out.push_str(&format!(" + {} {deck}@{}+{}", l.name(), from / 4.0, to - from));
    }
    out
}

/// The technique as the status line shows it: the family and the program's top layers.
pub fn label(p: &Plan) -> String {
    let mut names: Vec<String> = Vec::new();
    if let Some(m) = p.fx {
        names.push(m.info().name.to_owned());
    }
    if let Some(q) = p.pattern {
        names.push(target_name(q.target).to_owned());
    }
    names.extend(p.layers.iter().flatten().map(Layer::name));
    names.dedup();
    let mut out = p.kind.name().to_owned();
    for n in names.iter().take(2) {
        out.push_str(" + ");
        out.push_str(n);
    }
    if names.len() > 2 {
        out.push_str(&format!(" +{}", names.len() - 2));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::fx;

    fn plan() -> Plan {
        Plan {
            kind: Kind::LongBlend,
            out_at: 100.0,
            in_at: 0.0,
            bars: 16.0,
            swap: 8.0,
            rate: [0.0; 2],
            shift: 0,
            looped: None,
            double_vocal: false,
            stems: false,
            curve: crate::flow::Curve::PRIOR,
            trigger: None,
            pad: None,
            fx: None,
            station: None,
            pattern: None,
            loop_move: None,
            layers: [None; MAX_EXTRA],
            id: 0,
            meter: [4.0; 2],
        }
    }

    fn roll(at: f64, seed: &mut u64) -> Pattern {
        loop {
            let q = fx::sample_pattern(16.0, false, &[], seed);
            if matches!(q.target, Target::Loop { .. }) {
                return Pattern { at, ..q };
            }
        }
    }

    fn effect(family: Family, side: u8, at: f64, seed: &mut u64) -> Layer {
        loop {
            let m = fx::sample_fx(Kind::LongBlend, 16.0, seed);
            if m.info().family == family {
                return Layer { side, mv: Move::Fx(FxMove { at, beats: 8.0, next: side == 1, ..m }) };
            }
        }
    }

    #[test]
    fn programs_respect_the_engines_resources() {
        let mut seed = 7;
        let p = plan();
        let a = Layer { side: 0, mv: Move::Pattern(roll(8.0, &mut seed)) };
        let b = Layer { side: 0, mv: Move::Pattern(roll(8.0, &mut seed)) };
        let one = with(&p, a).unwrap();
        assert!(fits(&one));
        // Two rolls at once on one deck, but one on each deck is fine.
        assert!(!fits(&with(&one, b).unwrap()));
        assert!(fits(&with(&one, Layer { side: 1, ..b }).unwrap()));
        // A wash on A, then a second wash over it is out; a delay with it is in, a third effect is not.
        let wash = with(&p, effect(Family::Wash, 0, 4.0, &mut seed)).unwrap();
        assert!(!fits(&with(&wash, effect(Family::Wash, 0, 5.0, &mut seed)).unwrap()));
        let two = with(&wash, effect(Family::Delay, 0, 6.0, &mut seed)).unwrap();
        assert!(fits(&two));
        assert!(!fits(&with(&two, effect(Family::Crush, 0, 1.0, &mut seed)).unwrap()));
        // A brake stays the plan's own; a full program takes no more.
        let brake = Layer { side: 0, mv: Move::Act(15.0, Act::Brake(2.0)) };
        assert!(!fits(&with(&p, brake).unwrap()));
        let mut full = p;
        full.layers = [Some(a); MAX_EXTRA];
        assert!(with(&full, a).is_none());
    }

    #[test]
    fn mutated_layers_stay_on_the_grid() {
        let mut seed = 11;
        let mut p = with(&plan(), effect(Family::Delay, 0, 12.0, &mut seed)).unwrap();
        p = with(&p, Layer { side: 1, mv: Move::Pattern(roll(15.0, &mut seed)) }).unwrap();
        for _ in 0..500 {
            if let Some(q) = mutate(&p, &mut seed) {
                for l in q.layers.iter().flatten() {
                    let (from, _) = l.span();
                    assert!((0.0..=q.bars * 4.0).contains(&from) && (from * 4.0).fract() == 0.0);
                }
            }
        }
    }

    #[test]
    fn the_search_is_bounded_and_keeps_what_raises_the_score() {
        let mut seed = 3;
        let mut calls = 0;
        let budget = Budget { evals: 50, time: Duration::from_secs(5) };
        let out = search(
            &[(0.0, plan())],
            |_, s| Some(Layer { side: 0, mv: Move::Pattern(roll((next_bar(s) * 15.0).floor(), s)) }),
            |p| {
                calls += 1;
                p.layers.iter().flatten().count() as f32
            },
            budget,
            &mut seed,
        );
        assert!(calls <= budget.evals + 2);
        assert!(out.windows(2).all(|w| w[0].0 >= w[1].0));
        assert!(out[0].1.layers.iter().flatten().count() >= 1 && fits(&out[0].1));
        let none = search(&[(1.0, plan())], |_, _| None, |_| 0.0, Budget { evals: 0, time: Duration::ZERO }, &mut seed);
        assert_eq!(none.len(), 1);
    }

    #[test]
    fn a_program_is_forty_lanes_at_sixteenths_with_its_events() {
        let mut seed = 5;
        let mut p = plan();
        p.bars = 8.0;
        p = with(&p, effect(Family::Delay, 0, 4.0, &mut seed)).unwrap();
        let l = crate::flow::lanes::of(&p);
        assert_eq!(l.rows.len(), 8 * crate::flow::lanes::STEPS);
        assert_eq!(l.events.len(), 1);
        assert_eq!(l.events[0].step, 4 * crate::flow::lanes::STEPS);
        assert!(l.rows.iter().any(|r| r[31] >= 1.0));
        assert_eq!(l.line().matches('=').count(), crate::flow::lanes::CONTROLS);
    }

    fn next_bar(seed: &mut u64) -> f64 {
        f64::from(crate::flow::next(seed))
    }
}
