//! Flow's composition layer. A transition is a program: the plan's base mix (fader, EQ and stem curves, its
//! loop, pad part, effect, scene, pattern and one-shot) with layers on top, each a move on one deck's grid with
//! its own start and length, so moves overlap, chain or answer each other between the decks.

use std::time::Duration;

use djsugar_engine::scratch::techniques;
use sugar_engine::LoopEdit;

use super::fx::{Family, FxMove, Key, LoopKind, LoopMove, Pattern, StationMove, Target};
use super::{Act, Aura, Kind, Plan};

/// Room for layers beyond the plan's own moves; how many play is capped by the engine's resources in [`fits`].
pub const MAX_EXTRA: usize = 8;
/// Effects one deck's pad unit takes at once (its first slot is the deck's own).
pub const FX_PER_DECK: usize = 2;

pub type Layers = [Option<Layer>; MAX_EXTRA];

/// A move a layer plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    Fx(FxMove),
    /// A stab, cue juggle, roll or EQ, stem or fader trade pattern.
    Pattern(Pattern),
    /// A loop sized by a lane, bars down to a buzz and back.
    Loop(LoopMove),
    /// A one-shot at a bar of the window: a scratch, or a brake or spinback ending the first song.
    Act(f64, Act),
    /// An FX station scene (one at a time: the station is shared).
    Station(StationMove),
    /// A pad studio part from bar `at` for `bars`, made from the seed.
    Pad {
        at: f64,
        bars: f64,
        part: super::pads::Use,
        seed: u64,
    },
    /// A captured sample of this use, from bar `at` for `bars`.
    Sample {
        at: f64,
        bars: f64,
        how: super::capture::Use,
    },
    /// A tempo bend and, on the next song, semitones, eased in over `bars` from `at`.
    Bend {
        at: f64,
        bars: f64,
        rate: f32,
        shift: i8,
    },
    /// The deck's upfader from `from` to `to` over `bars` from `at`, held at `from` before and `to` after: the next
    /// song brought up on its channel, the first ridden down, or over no time a cut.
    Fader {
        at: f64,
        bars: f64,
        from: f32,
        to: f32,
    },
    /// A hand on the deck from bar `at` for `bars`, let go at the end.
    Live {
        at: f64,
        bars: f64,
        hand: Hand,
    },
}

/// What a live hand does on its deck.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hand {
    /// An EQ band killed: 0 low, 1 mid, 2 high.
    Kill(u8),
    /// A stem muted, or every other one muted.
    Mute(u8),
    Solo(u8),
    /// A stem sent into its effect.
    StemFx(u8),
    /// A roll of this many beats, triplet and dotted sizes too.
    Roll(f32),
    /// Slip held while the song plays backwards, back where it would be on letting go: a censor.
    Censor,
    /// Slip held over a beat jump of this many beats.
    SlipJump(f32),
    /// The jog pushed, a bend of this fraction of speed while held.
    Nudge(f32),
    /// One press at the start: the loop changed, a beat jump, a hot cue (from 0).
    Edit(LoopEdit),
    Jump(f32),
    Cue(u8),
}

impl Hand {
    /// Held over its span and let go at the end, rather than pressed once.
    pub fn held(self) -> bool {
        !matches!(self, Self::Edit(_) | Self::Jump(_) | Self::Cue(_))
    }

    fn what(self) -> What {
        match self {
            Self::Kill(_) | Self::Mute(_) | Self::Solo(_) | Self::StemFx(_) => What::Trade,
            Self::Roll(_) | Self::Censor | Self::SlipJump(_) => What::Roll,
            Self::Nudge(_) => What::Bend,
            Self::Edit(_) => What::Loop,
            Self::Jump(_) | Self::Cue(_) => What::Cue,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Kill(_) => "eq kill",
            Self::Mute(_) => "stem mute",
            Self::Solo(_) => "stem solo",
            Self::StemFx(_) => "stem fx",
            Self::Roll(_) => "roll",
            Self::Censor => "censor",
            Self::SlipJump(_) => "slip jump",
            Self::Nudge(_) => "jog nudge",
            Self::Edit(LoopEdit::Halve) => "loop halve",
            Self::Edit(LoopEdit::Double) => "loop double",
            Self::Edit(LoopEdit::Move(_)) => "loop move",
            Self::Edit(LoopEdit::Reloop) => "reloop",
            Self::Jump(_) => "beat jump",
            Self::Cue(_) => "hot cue",
        }
    }
}

/// One layer: a move on the first song's deck (side 0) or the next one's (side 1); `words` when lyrics placed it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub side: u8,
    pub mv: Move,
    pub words: bool,
}

/// The safety cap on a layer's tempo bend, as a fraction, and key move, in semitones; how far within them a
/// bend goes is learned (see the brain's bend scale).
pub const BEND_CAP: f32 = 0.08;
pub const SHIFT_CAP: i8 = 4;

impl Layer {
    /// Its start and end in beats from the window's start.
    pub fn span(&self) -> (f64, f64) {
        match self.mv {
            Move::Fx(m) => (m.at * 4.0, m.at * 4.0 + m.beats),
            Move::Pattern(q) => (q.at * 4.0, q.at * 4.0 + q.rhythm.beats()),
            Move::Loop(l) => (l.at * 4.0, l.at * 4.0 + l.beats),
            Move::Act(at, a) => (at * 4.0, at * 4.0 + act_beats(a)),
            Move::Station(m) => (m.at * 4.0, m.at * 4.0 + m.beats),
            Move::Pad { at, bars, .. } | Move::Sample { at, bars, .. } | Move::Bend { at, bars, .. } => {
                (at * 4.0, (at + bars) * 4.0)
            }
            // A cut or a press over no time still takes its quarter beat.
            Move::Fader { at, bars, .. } | Move::Live { at, bars, .. } => (at * 4.0, (at + bars.max(0.0625)) * 4.0),
        }
    }

    fn what(&self) -> What {
        match self.mv {
            Move::Fx(m) => What::Fx(m.info().family),
            Move::Pattern(q) => pattern_what(q),
            Move::Loop(_) => What::Loop,
            Move::Act(_, Act::Scratch(_)) => What::Scratch,
            Move::Act(..) => What::Stop,
            Move::Station(m) => What::Station(super::fx::scene_family(m.scene)),
            Move::Pad { part, .. } => What::PadPart(part),
            Move::Sample { .. } => What::Sample,
            Move::Bend { .. } => What::Bend,
            Move::Fader { .. } => What::Trade,
            Move::Live { hand, .. } => hand.what(),
        }
    }

    /// What it plays, in a word or two.
    pub fn name(&self) -> String {
        match self.mv {
            Move::Fx(m) => m.info().name.to_owned(),
            Move::Pattern(q) => target_name(q.target).to_owned(),
            Move::Loop(l) => format!("{:?} loop", LoopKind::of(l.least(), 120.0)).to_lowercase(),
            Move::Act(_, Act::Scratch(s)) => {
                techniques::NAMES.get(usize::from(s.tech)).copied().unwrap_or("scratch").to_owned()
            }
            Move::Act(_, Act::Brake(_)) => "brake".to_owned(),
            Move::Act(_, Act::Spin(_)) => "spinback".to_owned(),
            Move::Station(m) => format!("{:?}", m.scene).to_lowercase(),
            Move::Pad { part, .. } => format!("{part:?} pads").to_lowercase(),
            Move::Sample { how, .. } => format!("{how:?} sample").to_lowercase(),
            Move::Bend { shift, .. } => (if shift != 0 { "key move" } else { "tempo bend" }).to_owned(),
            Move::Fader { .. } => "upfader".to_owned(),
            Move::Live { hand, .. } => hand.name().to_owned(),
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
    Sample,
    Bend,
}

impl What {
    /// Timed on the beat grid: wrong without one.
    fn timed(self) -> bool {
        matches!(self, Self::Roll | Self::Loop | Self::Trade | Self::Scratch | Self::Cue | Self::Sample)
    }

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
            Self::Pad | Self::PadPart(_) | Self::Sample => 3,
            Self::Trade | Self::Bend => 4,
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
    if let Some(l) = p.loop_move {
        put(u8::from(l.next), l.at * 4.0, l.at * 4.0 + l.beats, What::Loop, false);
    }
    if let Some((u, _)) = p.pad {
        put(0, 0.0, window, What::PadPart(u), false);
    }
    for l in p.layers.iter().flatten() {
        let (from, to) = l.span();
        put(l.side, from, to.min(window.max(from)), l.what(), true);
    }
    out
}

/// The trade pattern playing on `key`: the plan's own, else a layer's (one a control, by [`fits`]).
pub fn trade_on(p: &Plan, key: Key) -> Option<Pattern> {
    let on = |q: &Pattern| match (q.target, key) {
        (Target::Fader, Key::Fade) => true,
        (Target::Eq(b), Key::Eq(_, k)) | (Target::Stem(b), Key::Stem(_, k)) => b == k,
        _ => false,
    };
    let layers = p.layers.iter().flatten().filter_map(|l| if let Move::Pattern(q) = l.mv { Some(q) } else { None });
    p.pattern.into_iter().chain(layers).find(on)
}

/// The tempo bend and key shift the layers add `bar` bars in; the shift is held over the layer.
pub fn bends(p: &Plan, bar: f64) -> ([f64; 2], i8) {
    let (mut rate, mut shift) = ([0.0; 2], 0);
    for l in p.layers.iter().flatten() {
        if let Move::Bend { at, bars, rate: r, shift: k } = l.mv
            && bar >= at
            && bar < at + bars
        {
            // Eased in and back out over up to two bars each end, so the tempo never jumps.
            let ease = (bars * 0.5).clamp(0.125, 2.0);
            let t = ((bar - at) / ease).min((at + bars - bar) / ease).clamp(0.0, 1.0);
            rate[usize::from(l.side.min(1))] += f64::from(r) * t;
            if l.side == 1 {
                shift += k;
            }
        }
    }
    (rate, shift)
}

/// The live hands [`sample_live`] draws, each with the decoder's move types it stands for (none: a move the data
/// has no rate for); the last three need stems.
const LIVE: [&[&str]; 12] =
    [&["fader"], &["eq_kill"], &[], &[], &[], &[], &[], &["beatjump"], &["hotcue_jump"], &["stem_mute"], &[], &[]];

fn live_hands(stems: bool) -> &'static [&'static [&'static str]] {
    if stems { &LIVE } else { &LIVE[..9] }
}

/// The measured move types a live hand may be, with stems or without.
pub fn live_types(stems: bool) -> Vec<&'static str> {
    live_hands(stems).iter().flat_map(|t| t.iter().copied()).collect()
}

/// The decoder's move type a layer stands for, where it has one.
pub fn move_type(l: &Layer) -> Option<&'static str> {
    let first = |t: &'static [&'static str]| t.first().copied();
    match l.mv {
        Move::Fx(f) => first(f.info().family.move_types()),
        Move::Pattern(q) => match q.target {
            Target::Fader => Some("fader"),
            Target::Eq(_) => Some("eq"),
            Target::Stem(_) => Some("stem_mute"),
            _ => None,
        },
        Move::Loop(_) => Some("loop"),
        Move::Bend { .. } => Some("rate"),
        Move::Fader { .. } => Some("fader"),
        Move::Live { hand, .. } => first(LIVE[hand_index(hand)]),
        _ => None,
    }
}

fn hand_index(h: Hand) -> usize {
    match h {
        Hand::Kill(_) => 1,
        Hand::Roll(_) => 2,
        Hand::Censor => 3,
        Hand::SlipJump(_) => 4,
        Hand::Nudge(_) => 5,
        Hand::Edit(_) => 6,
        Hand::Jump(_) => 7,
        Hand::Cue(_) => 8,
        Hand::Mute(_) => 9,
        Hand::Solo(_) => 10,
        Hand::StemFx(_) => 11,
    }
}

/// A live hand drawn for a program on `side`: the upfader ridden or cut, an EQ kill, a stem muted, soloed or
/// sent (with stems), a roll of a straight, triplet or dotted size, a censor, a slip jump, a jog nudge, a loop
/// edit, a beat jump or a hot cue; which one by the move prior's rates lifted by the types already `moving`.
pub fn sample_live(p: &Plan, side: u8, moving: &[&str], seed: &mut u64) -> Layer {
    let pick = |seed: &mut u64, n: usize| ((super::next(seed) * n as f32) as usize).min(n - 1);
    let at = (f64::from(super::next(seed)) * p.bars).floor();
    let left = (p.bars - at).max(0.25);
    let hand = |bars: f64, hand: Hand| Move::Live { at, bars: bars.min(left), hand };
    let beats = |seed: &mut u64| [0.25, 0.5, 1.0][pick(seed, 3)];
    let prior = super::move_prior::get();
    let stem = prior.mute_stem(super::next(seed));
    let mv = match prior.pick(live_hands(p.stems), moving, super::next(seed)) {
        0 if side == 1 => {
            Move::Fader { at: 0.0, bars: [2.0_f64, 4.0, 8.0][pick(seed, 3)].min(p.bars), from: 0.0, to: 1.0 }
        }
        0 => Move::Fader { at, bars: [0.0_f64, 1.0, 2.0][pick(seed, 3)].min(left), from: 1.0, to: 0.0 },
        1 => hand(beats(seed), Hand::Kill(pick(seed, 3) as u8)),
        2 => {
            let sizes = djsugar_engine::ODD_SIZES.iter().chain(&[0.25, 0.5, 1.0]).filter(|&&s| s <= 2.0);
            let sizes: Vec<f64> = sizes.copied().collect();
            hand(0.25, Hand::Roll(sizes[pick(seed, sizes.len())] as f32))
        }
        3 => hand(0.25, Hand::Censor),
        4 => hand(0.5, Hand::SlipJump([-2.0, -1.0, 1.0][pick(seed, 3)])),
        5 => hand(0.25, Hand::Nudge([-1.0, 1.0][pick(seed, 2)] * 0.01)),
        6 => hand(
            0.0,
            Hand::Edit([LoopEdit::Halve, LoopEdit::Double, LoopEdit::Move(-1.0), LoopEdit::Reloop][pick(seed, 4)]),
        ),
        7 => hand(0.0, Hand::Jump([-4.0, 4.0, 8.0, 16.0][pick(seed, 4)])),
        8 => hand(0.0, Hand::Cue(pick(seed, 4) as u8)),
        9 => hand(beats(seed) * 4.0, Hand::Mute(stem)),
        10 => hand(beats(seed) * 4.0, Hand::Solo(stem)),
        _ => hand(1.0, Hand::StemFx(stem)),
    };
    Layer { side, mv, words: false }
}

/// Each deck's upfader `bar` bars in by the layers' rides, 1 where none: the lowest a ride holds it.
pub fn faders(p: &Plan, bar: f64) -> [f32; 2] {
    let mut out = [1.0f32; 2];
    for l in p.layers.iter().flatten() {
        if let Move::Fader { at, bars, from, to } = l.mv {
            let t =
                if bars > 0.0 { ((bar - at) / bars).clamp(0.0, 1.0) as f32 } else { f32::from(u8::from(bar >= at)) };
            let side = usize::from(l.side.min(1));
            out[side] = out[side].min(from + (to - from) * t);
        }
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
        let ok = match l.mv {
            Move::Pattern(q) => !matches!(q.target, Target::Stem(_)) || p.stems,
            // A stop ends the first song only, at most once and with nothing on its deck after.
            Move::Act(_, Act::Brake(_) | Act::Spin(_)) => l.side == 0 && p.trigger.is_none(),
            Move::Fx(m) => m.next == (l.side == 1),
            Move::Loop(m) => m.next == (l.side == 1),
            Move::Bend { rate, shift, .. } => {
                rate.abs() <= BEND_CAP && shift.abs() <= SHIFT_CAP && (shift == 0 || l.side == 1)
            }
            Move::Sample { bars, .. } | Move::Pad { bars, .. } => bars > 0.0,
            Move::Fader { bars, from, to, .. } => {
                bars >= 0.0 && (0.0..=1.0).contains(&from) && (0.0..=1.0).contains(&to)
            }
            Move::Live { bars, hand, .. } => {
                bars >= 0.0
                    && match hand {
                        Hand::Kill(b) => b < 3,
                        Hand::Mute(k) | Hand::Solo(k) | Hand::StemFx(k) => p.stems && k < 4,
                        Hand::Roll(b) => b >= djsugar_engine::SHORTEST_LOOP_BEATS as f32 && b <= 32.0,
                        Hand::Nudge(f) => f.abs() <= BEND_CAP,
                        Hand::Cue(n) => usize::from(n) < djsugar_engine::NUM_HOTCUES,
                        Hand::SlipJump(b) | Hand::Jump(b) => b != 0.0 && b.abs() <= 64.0,
                        Hand::Edit(LoopEdit::Move(b)) => b != 0.0 && b.abs() <= 64.0,
                        Hand::Censor | Hand::Edit(_) => true,
                    }
            }
            Move::Act(..) | Move::Station(_) => true,
        };
        if !ok {
            return false;
        }
    }
    let stops =
        p.layers.iter().flatten().filter(|l| matches!(l.mv, Move::Act(_, Act::Brake(_) | Act::Spin(_)))).count();
    let samples = p.layers.iter().flatten().filter(|l| matches!(l.mv, Move::Sample { .. })).count();
    let stations = usize::from(p.station.is_some())
        + p.layers.iter().flatten().filter(|l| matches!(l.mv, Move::Station(_))).count();
    if stops > 1 || samples > 1 || stations > 1 {
        return false;
    }
    // One trade a control: two would fight over its lane.
    let trades: Vec<Target> = p
        .pattern
        .into_iter()
        .chain(p.layers.iter().flatten().filter_map(|l| match l.mv {
            Move::Pattern(q) => Some(q),
            _ => None,
        }))
        .filter(|q| q.target.trades())
        .map(|q| q.target)
        .collect();
    if trades.iter().enumerate().any(|(i, t)| trades[i + 1..].contains(t)) {
        return false;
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
            // A stop ends its deck: nothing of that deck after it begins.
            let after_stop = (x.what == What::Stop && y.from > x.from) || (y.what == What::Stop && x.from > y.from);
            if x.side == y.side && x.extra && y.extra && after_stop {
                return false;
            }
            if x.side != y.side || overlap(x, y) <= 0.0 {
                continue;
            }
            if x.what == What::Bend && y.what == What::Bend {
                return false;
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
        Move::Station(m) => Some(Plan { station: Some(m), ..bare }),
        _ => None,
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

/// How many of the program's layers are timed on the beat grid.
pub fn beat_layers(p: &Plan) -> usize {
    spans(p).iter().filter(|v| v.extra && v.what.timed()).count()
}

/// Score taken off a program for what it stacks: each layer past the first costs more than the last (heard.md:
/// one or two typical), more for clean-blend genres; beat-timed moves cost by how unsure each song's grid is,
/// and a beat-locked base mix across a wide tempo gap costs too.
pub fn prior(a: &Aura, b: &Aura, p: &Plan) -> f32 {
    // Layers on one deck serving one idea (an exit: filter, echo, loop, stems together) count as one; the
    // critic judges whether they work. Only unrelated stacking pays the full cost.
    let all = p.layers.iter().flatten().count() as f32;
    let sides = (0..2u8).filter(|&d| p.layers.iter().flatten().any(|l| l.side == d)).count() as f32;
    let n = sides.max(all.min(1.0)) + (all - sides).max(0.0) * 0.3;
    let clean = [a, b].iter().any(|x| x.genre.as_deref().is_some_and(clean_genre));
    let step = if clean { 0.9 } else { 0.6 };
    let mut cost = step * (n - 1.0).max(0.0) * (1.0 + 0.5 * (n - 2.0).max(0.0));
    for v in spans(p).iter().filter(|v| v.extra && v.what.timed()) {
        let conf = if v.side == 0 { a.confidence } else { b.confidence };
        cost += 3.0 * (1.0 - conf / 0.6).clamp(0.0, 1.0);
    }
    let beat_base = matches!(p.kind, Kind::RollBuild | Kind::LongBlend | Kind::DrumBridge | Kind::LoopBridge);
    let conf = a.confidence.min(b.confidence);
    if beat_base {
        cost += 3.0 * (1.0 - conf / 0.6).clamp(0.0, 1.0);
        let gap = (b.bpm / a.bpm.max(1.0)).log2().abs() as f32;
        // Half or double time counts as near; past about 8 % the beats cannot be held together.
        let gap = gap.min((gap - 1.0).abs());
        cost += 4.0 * ((gap - 0.11) / 0.15).clamp(0.0, 1.0);
    }
    cost
}

/// Genres mixed mostly with clean blends and fades, few effects (genres.md: pop, Greek, Latin, ballads).
fn clean_genre(g: &str) -> bool {
    let g = g.to_ascii_lowercase();
    ["pop", "greek", "laika", "entechno", "latin", "ballad", "schlager", "r&b", "soul"].iter().any(|k| g.contains(k))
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

/// How long and how much the search may take, and how wide its beam; it stops at whichever comes first.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub evals: usize,
    pub time: Duration,
    pub width: usize,
}

/// The time a plan may take on any device, and the measured cost of one score in nanoseconds (0 unmeasured).
const PLAN_TIME: Duration = Duration::from_millis(18);
static SCORE_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Budget {
    /// Sized to this device from the scores it has timed: as many as fit [`PLAN_TIME`], the beam widened
    /// on a fast core and narrowed on a slow one.
    pub fn adaptive() -> Self {
        let ns = SCORE_NS.load(std::sync::atomic::Ordering::Relaxed);
        let evals = (PLAN_TIME.as_nanos() as u64).checked_div(ns).map_or(240, |n| n.clamp(24, 4000) as usize);
        Self { evals, time: PLAN_TIME, width: (evals / 60).clamp(2, 12) }
    }

    /// Keeps the measured cost of a score, a running mean over searches.
    fn measured(took: Duration, evals: usize) {
        if evals == 0 {
            return;
        }
        let now = took.as_nanos() as u64 / evals as u64;
        let old = SCORE_NS.load(std::sync::atomic::Ordering::Relaxed);
        let mean = if old == 0 { now } else { (old * 3 + now) / 4 };
        SCORE_NS.store(mean.max(1), std::sync::atomic::Ordering::Relaxed);
    }
}

/// Layers tried per program and depth, and mutations of the best few.
const TRIES: usize = 4;
const MUTATIONS: usize = 6;

/// How many layers a program carries, learned: counts start from heard.md (one or two moves typical, more
/// rarer) and rise with each program that went well. `draw` samples a target count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Counts(pub [f32; MAX_EXTRA + 1]);

impl Counts {
    pub const PRIOR: Self = Self([3.0, 8.0, 5.0, 2.0, 1.0, 0.5, 0.25, 0.15, 0.1]);

    pub fn draw(&self, seed: &mut u64) -> usize {
        let total: f32 = self.0.iter().sum();
        let mut r = super::next(seed) * total;
        for (k, &c) in self.0.iter().enumerate() {
            if r < c {
                return k;
            }
            r -= c;
        }
        MAX_EXTRA
    }

    pub fn learn(&mut self, layers: usize, good: bool) {
        let c = &mut self.0[layers.min(MAX_EXTRA)];
        *c = if good { *c + 1.0 } else { (*c - 0.5).max(0.05) };
    }
}

/// Composes programs from the best plans (`beams`, with the score offsets their features leave out): each grown
/// to a layer count drawn from `counts` (not only greedy), a beam over layers that raise the score, mutations
/// of the best and crossover of the best two. Every program scored, best first.
pub fn search(
    beams: &[(f32, Plan)],
    counts: &Counts,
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
    for &(off, p) in beams {
        let want = counts.draw(seed);
        let mut q = p;
        for _ in 0..want * TRIES {
            if q.layers.iter().flatten().count() >= want {
                break;
            }
            if let Some(r) = propose(&q, seed).and_then(|l| with(&q, l)).filter(fits) {
                q = r;
            }
        }
        if q != p && !over(&mut evals) {
            pool.push((score(&q) + off, off, q));
        }
    }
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
        children.truncate(budget.width);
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
    Budget::measured(crate::clock::elapsed(start), evals.min(budget.evals).max(1));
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
            Move::Station(m) => m.at = place(m.at),
            Move::Pad { at, .. }
            | Move::Sample { at, .. }
            | Move::Bend { at, .. }
            | Move::Fader { at, .. }
            | Move::Live { at, .. } => *at = place(*at),
        },
        1 => match &mut l.mv {
            Move::Fx(m) => m.beats = (m.beats * if shift > 0.0 { 2.0 } else { 0.5 }).clamp(1.0, 32.0),
            Move::Station(m) => m.beats = (m.beats * if shift > 0.0 { 2.0 } else { 0.5 }).clamp(1.0, 32.0),
            Move::Pad { bars, .. }
            | Move::Sample { bars, .. }
            | Move::Bend { bars, .. }
            | Move::Fader { bars, .. }
            | Move::Live { bars, .. } => {
                *bars = (*bars * if shift > 0.0 { 2.0 } else { 0.5 }).clamp(0.25, p.bars.max(0.25));
            }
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
            ride: None,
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

    fn live(side: u8, at: f64, bars: f64, hand: Hand) -> Layer {
        Layer { side, mv: Move::Live { at, bars, hand }, words: false }
    }

    /// The next song comes up on its upfader and the first is cut on its own, each held either side of its ride.
    #[test]
    fn upfader_rides_hold_either_side() {
        let p = plan();
        let up = Layer { side: 1, mv: Move::Fader { at: 2.0, bars: 4.0, from: 0.0, to: 1.0 }, words: false };
        let cut = Layer { side: 0, mv: Move::Fader { at: 12.0, bars: 0.0, from: 1.0, to: 0.0 }, words: false };
        let q = with(&with(&p, up).unwrap(), cut).unwrap();
        assert!(fits(&q));
        assert_eq!(faders(&q, 0.0), [1.0, 0.0]);
        assert_eq!(faders(&q, 4.0), [1.0, 0.5]);
        assert_eq!(faders(&q, 11.9), [1.0, 1.0]);
        assert_eq!(faders(&q, 12.0), [0.0, 1.0]);
        assert_eq!(crate::flow::moves(&q, 4.0).faders, [1.0, 0.5]);
        assert_eq!(crate::flow::moves(&p, 4.0).faders, [1.0, 1.0]);
        let loud = Layer { side: 1, mv: Move::Fader { at: 2.0, bars: 4.0, from: 0.0, to: 1.5 }, words: false };
        assert!(!fits(&with(&p, loud).unwrap()));
    }

    /// Live hands fit as the deck allows: stems only with stems, one hand on a playhead at a time, rolls of
    /// triplet sizes, nudges within the bend cap.
    #[test]
    fn live_hands_fit_the_deck() {
        let p = plan();
        assert!(fits(&with(&p, live(0, 4.0, 1.0, Hand::Kill(0))).unwrap()));
        assert!(!fits(&with(&p, live(0, 4.0, 1.0, Hand::Kill(3))).unwrap()));
        assert!(!fits(&with(&p, live(0, 4.0, 1.0, Hand::Solo(3))).unwrap()));
        let stems = Plan { stems: true, ..p };
        assert!(fits(&with(&stems, live(0, 4.0, 1.0, Hand::Solo(3))).unwrap()));
        assert!(fits(&with(&stems, live(1, 4.0, 2.0, Hand::StemFx(0))).unwrap()));
        let triplet = with(&p, live(0, 8.0, 0.5, Hand::Roll(1.0 / 3.0))).unwrap();
        assert!(fits(&triplet));
        // A censor over the roll fights it for the playhead; on the other deck it does not.
        assert!(!fits(&with(&triplet, live(0, 8.0, 0.25, Hand::Censor)).unwrap()));
        assert!(fits(&with(&triplet, live(1, 8.0, 0.25, Hand::Censor)).unwrap()));
        assert!(fits(&with(&p, live(0, 4.0, 0.5, Hand::Nudge(0.02))).unwrap()));
        assert!(!fits(&with(&p, live(0, 4.0, 0.5, Hand::Nudge(0.5))).unwrap()));
        for hand in [
            Hand::Edit(LoopEdit::Halve),
            Hand::Edit(LoopEdit::Double),
            Hand::Edit(LoopEdit::Move(-1.0)),
            Hand::Edit(LoopEdit::Reloop),
            Hand::Jump(4.0),
            Hand::SlipJump(-2.0),
            Hand::Cue(2),
        ] {
            let l = live(0, 6.0, 0.0, hand);
            assert!(fits(&with(&p, l).unwrap()), "{}", l.name());
            assert!(!l.name().is_empty());
        }
        assert!(!fits(&with(&p, live(0, 6.0, 0.0, Hand::Jump(0.0))).unwrap()));
        assert!(Hand::Censor.held() && !Hand::Jump(1.0).held());
    }

    /// Every live hand drawn fits a plan with nothing else on it, with stems and without.
    #[test]
    fn drawn_live_hands_fit() {
        let mut seed = 7;
        for stems in [false, true] {
            let p = Plan { stems, ..plan() };
            for n in 0..400 {
                let l = sample_live(&p, (n % 2) as u8, &[], &mut seed);
                assert!(fits(&with(&p, l).unwrap()), "{l:?}");
            }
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
                return Layer { side, mv: Move::Fx(FxMove { at, beats: 8.0, next: side == 1, ..m }), words: false };
            }
        }
    }

    #[test]
    fn programs_respect_the_engines_resources() {
        let mut seed = 7;
        let p = plan();
        let a = Layer { side: 0, mv: Move::Pattern(roll(8.0, &mut seed)), words: false };
        let b = Layer { side: 0, mv: Move::Pattern(roll(8.0, &mut seed)), words: false };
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
        let brake = Layer { side: 0, mv: Move::Act(15.0, Act::Brake(2.0)), words: false };
        assert!(fits(&with(&p, brake).unwrap()));
        assert!(!fits(&with(&p, Layer { side: 1, ..brake }).unwrap()));
        // Nothing plays on a deck after its stop; one scene, one sample and one trade a control at a time.
        let late = Layer { side: 0, mv: Move::Pattern(roll(15.5, &mut seed)), words: false };
        assert!(!fits(&with(&with(&p, brake).unwrap(), late).unwrap()));
        let station =
            Layer { side: 0, mv: Move::Station(fx::sample_station(Kind::LongBlend, 16.0, &mut seed)), words: false };
        assert!(fits(&with(&p, station).unwrap()));
        assert!(!fits(&with(&with(&p, station).unwrap(), station).unwrap()));
        let sample = Layer {
            side: 0,
            mv: Move::Sample { at: 4.0, bars: 4.0, how: crate::flow::capture::Use::Bridge },
            words: false,
        };
        assert!(!fits(&with(&with(&p, sample).unwrap(), Layer { side: 1, ..sample }).unwrap()));
        let bend = Layer { side: 1, mv: Move::Bend { at: 0.0, bars: 4.0, rate: 0.02, shift: 1 }, words: false };
        assert!(fits(&with(&p, bend).unwrap()));
        assert!(!fits(&with(&p, Layer { side: 0, ..bend }).unwrap()));
        assert!(!fits(&with(&with(&p, bend).unwrap(), bend).unwrap()));
        let mut full = p;
        full.layers = [Some(a); MAX_EXTRA];
        assert!(Counts::PRIOR.0.len() == MAX_EXTRA + 1);
        assert!(with(&full, a).is_none());
    }

    fn song(bpm: f64, confidence: f32, genre: Option<&str>) -> Aura {
        Aura {
            bpm,
            grid: confidence > 0.0,
            confidence,
            key: None,
            bar: 240.0 / bpm,
            meter: 4,
            first: 0.0,
            length: 180.0,
            bars: Vec::new(),
            phrases: Vec::new(),
            lufs: None,
            intro: crate::flow::Edge::Beat,
            outro: crate::flow::Edge::Beat,
            genre: genre.map(Into::into),
            stems: false,
        }
    }

    #[test]
    fn the_prior_makes_each_extra_layer_pay_and_keeps_beat_moves_off_a_grid_unheard() {
        let mut seed = 5;
        let (a, b) = (song(120.0, 0.8, None), song(122.0, 0.8, None));
        let mut p = plan();
        let mut costs = vec![prior(&a, &b, &p)];
        for k in 0..4 {
            p = with(&p, effect([Family::Wash, Family::Delay][k % 2], (k / 2) as u8, 4.0, &mut seed)).unwrap();
            costs.push(prior(&a, &b, &p));
        }
        assert!(costs[1] == 0.0 && costs.windows(2).all(|w| w[1] >= w[0]), "{costs:?}");
        // Two layers on one deck (one idea) cost less than one on each deck (two unrelated things).
        let one = with(&plan(), effect(Family::Wash, 0, 4.0, &mut seed)).unwrap();
        let same = with(&one, effect(Family::Delay, 0, 4.0, &mut seed)).unwrap();
        let apart = with(&one, effect(Family::Delay, 1, 4.0, &mut seed)).unwrap();
        assert!(prior(&a, &b, &same) < prior(&a, &b, &apart));
        let greek = song(120.0, 0.8, Some("Greek pop"));
        assert!(prior(&greek, &b, &p) > prior(&a, &b, &p));
        // A roll on a song whose grid was never heard costs more than any mix is worth.
        let rolled = with(&plan(), Layer { side: 0, mv: Move::Pattern(roll(8.0, &mut seed)), words: false }).unwrap();
        let gridless = song(120.0, 0.0, None);
        assert!(prior(&gridless, &b, &rolled) >= 3.0 + prior(&a, &b, &rolled));
        // A beat-locked blend across a 20 % tempo gap is priced out; half time is near.
        assert!(prior(&song(100.0, 0.8, None), &b, &plan()) >= 3.0);
        assert!(prior(&song(61.0, 0.8, None), &b, &plan()) < 0.5);
    }

    #[test]
    fn mutated_layers_stay_on_the_grid() {
        let mut seed = 11;
        let mut p = with(&plan(), effect(Family::Delay, 0, 12.0, &mut seed)).unwrap();
        p = with(&p, Layer { side: 1, mv: Move::Pattern(roll(15.0, &mut seed)), words: false }).unwrap();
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
        let budget = Budget { evals: 50, time: Duration::from_secs(5), width: 4 };
        let out = search(
            &[(0.0, plan())],
            &Counts::PRIOR,
            |_, s| Some(Layer { side: 0, mv: Move::Pattern(roll((next_bar(s) * 15.0).floor(), s)), words: false }),
            |p| {
                calls += 1;
                p.layers.iter().flatten().count() as f32
            },
            budget,
            &mut seed,
        );
        assert!(calls <= budget.evals + 3);
        assert!(out.windows(2).all(|w| w[0].0 >= w[1].0));
        assert!(out[0].1.layers.iter().flatten().count() >= 1 && fits(&out[0].1));
        let zero = Budget { evals: 0, time: Duration::ZERO, width: 1 };
        let none = search(&[(1.0, plan())], &Counts::PRIOR, |_, _| None, |_| 0.0, zero, &mut seed);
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
