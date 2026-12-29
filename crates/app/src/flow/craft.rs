//! Transition craft: the DJ recipe a pair gets, the bars it runs by genre or tempo, and where its swap may fall
//! around the singing. Odds come from the learned technique classes, the Greek set prior and DJ Norita's moves.

use super::lyrics::Index;
use super::{Aura, Kind, Plan, gap, next};

/// The recipes Flow plays between two songs, each a set of lanes over the window ([`super::moves`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recipe {
    /// B's lows cut under A, the basses swapped on a phrase line.
    BassSwap,
    /// The same EQ blend over its shortest: eight bars, sixteen when eight are under the least blend.
    ShortEq,
    /// B's drums first under A, its bass on the swap, its voice once A's is gone (stems).
    DrumsFirst,
    /// B's voice over A's instrumental (stems).
    Acapella,
    /// A rises out through a high-pass, B comes up under it.
    Filter,
    /// A's bar looped under B into B's phrase.
    LoopOut,
    /// An echo thrown on A's last line or beat, B on the next downbeat.
    EchoThrow,
    /// A cut on the 1 with a short echo tail.
    QuickCut,
    /// A's voice or drums alone over B's last bar before its drop, then the cut (stems).
    StemHandoff,
    /// A's last beats rolled shorter under a rising filter, cut on the 1 into B's drop.
    RollCut,
}

impl Recipe {
    pub const ALL: [Self; 10] = [
        Self::BassSwap,
        Self::ShortEq,
        Self::DrumsFirst,
        Self::Acapella,
        Self::Filter,
        Self::LoopOut,
        Self::EchoThrow,
        Self::QuickCut,
        Self::StemHandoff,
        Self::RollCut,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::BassSwap => "bass swap",
            Self::ShortEq => "short EQ blend",
            Self::DrumsFirst => "drums first",
            Self::Acapella => "vocal over instrumental",
            Self::Filter => "filter out",
            Self::LoopOut => "loop out",
            Self::EchoThrow => "echo throw",
            Self::QuickCut => "quick cut",
            Self::StemHandoff => "stem handoff",
            Self::RollCut => "roll into a cut",
        }
    }

    /// The plan family that plays it, and whether it needs stems (None: either).
    pub fn kind(self) -> (Kind, Option<bool>) {
        match self {
            Self::BassSwap | Self::ShortEq => (Kind::LongBlend, Some(false)),
            Self::DrumsFirst => (Kind::LongBlend, Some(true)),
            Self::Acapella => (Kind::VocalHandoff, Some(true)),
            Self::Filter => (Kind::FilterExit, None),
            Self::LoopOut => (Kind::LoopBridge, None),
            Self::EchoThrow => (Kind::EchoOut, None),
            Self::QuickCut => (Kind::DropCut, None),
            Self::StemHandoff => (Kind::DropCut, Some(true)),
            Self::RollCut => (Kind::RollBuild, None),
        }
    }

    /// The recipe a plan plays.
    pub fn of(p: &Plan) -> Option<Self> {
        Some(match p.kind {
            Kind::LongBlend if p.stems => Self::DrumsFirst,
            Kind::LongBlend if p.bars <= 8.0 => Self::ShortEq,
            Kind::LongBlend => Self::BassSwap,
            Kind::VocalHandoff => Self::Acapella,
            Kind::FilterExit => Self::Filter,
            Kind::LoopBridge => Self::LoopOut,
            Kind::EchoOut => Self::EchoThrow,
            Kind::DropCut if p.ride.is_some() => Self::StemHandoff,
            Kind::DropCut => Self::QuickCut,
            Kind::RollBuild => Self::RollCut,
            _ => return None,
        })
    }

    /// Whether a plan plays this recipe within its bars.
    pub fn fits(self, p: &Plan, (lo, hi): (f64, f64)) -> bool {
        let (kind, stems) = self.kind();
        let ride = (self == Self::StemHandoff) == p.ride.is_some() || self == Self::Acapella;
        p.kind == kind && ride && stems.is_none_or(|s| s == p.stems) && p.bars >= lo - 1e-6 && p.bars <= hi + 1e-6
    }
}

/// Snaps bars to the lengths DJs mix over.
fn snap(x: f64) -> f64 {
    [1.0, 2.0, 4.0, 8.0, 16.0, 32.0]
        .into_iter()
        .min_by(|p, q| (p / x).ln().abs().total_cmp(&(q / x).ln().abs()))
        .unwrap_or(8.0)
}

/// A blend's bars for the pair: the Greek set prior's band for its genres, else the real mixes' median to upper
/// quartile for the genre, else the lower half of real blends at A's tempo; never under the least blend.
pub fn blend_bars(a: &Aura, b: &Aura) -> ((f64, f64), String) {
    let genre = a.genre.as_deref().or(b.genre.as_deref());
    let least = least(a);
    let ((lo, hi), from) = if let Some(g) = super::greek::prior().blend_bars(a.genre.as_deref(), b.genre.as_deref()) {
        (g, format!("{} set prior", genre.unwrap_or("Greek")))
    } else {
        let tp = super::transition_prior::prior();
        let l = tp.length_of(genre, a.bpm);
        // The owner likes them short: the genre's lower half, as for a tempo band.
        if genre.is_some() && l != tp.length {
            ((snap(l.p25), snap(l.p50)), format!("{} mixes", genre.unwrap_or_default()))
        } else {
            ((snap(l.p25), snap(l.p50)), format!("mixes at {:.0} BPM", a.bpm))
        }
    };
    let lo = lo.max(least);
    ((lo, hi.max(lo)), from)
}

/// The shortest blend: eight bars, sixteen when eight run under the least blend's seconds.
pub fn least(a: &Aura) -> f64 {
    let need = super::timing::blend_least(a.bar) - 1e-6;
    [8.0, 16.0].into_iter().find(|&x| x >= need).unwrap_or(16.0)
}

/// The bars each recipe runs: blends by the pair's band, the rest by what they are.
pub fn bars(r: Recipe, blend: (f64, f64), least: f64) -> (f64, f64) {
    match r {
        Recipe::BassSwap | Recipe::DrumsFirst | Recipe::Acapella => blend,
        Recipe::ShortEq => (least, least),
        // A filter out runs down to the echo's old four bars where A's form leaves no more: it took the echo's place.
        Recipe::Filter => (super::ECHO_LEAST, blend.1.min(8.0).max(least)),
        Recipe::LoopOut => (least, blend.1.min(8.0).max(least)),
        Recipe::EchoThrow => (super::ECHO_LEAST, super::ECHO_LEAST),
        Recipe::QuickCut => (1.0, 2.0),
        Recipe::StemHandoff => (2.0, 2.0),
        Recipe::RollCut => (2.0, 4.0),
    }
}

/// Every recipe's odds for the pair: the learned classes (cut, fade, EQ blend, filter, echo) split by DJ Norita's
/// move rates (stem mutes against EQ, loops), the genres' set habit tripling its own, none that cannot play.
pub fn odds(a: &Aura, b: &Aura, p: &Plan, together: bool, heard: bool, last: Option<Kind>) -> Vec<(Recipe, f32)> {
    let x = super::technique::input(a, b, p);
    let c = super::technique::classes(&x).unwrap_or_else(|| vec![0.2; 5]);
    let m = super::move_prior::get();
    let rate = |k: &str| m.per_min.get(k).copied().unwrap_or(0.0) as f32;
    let stems = a.stems && b.stems;
    let (st, eq) = (rate("stem_mute"), rate("eq") + rate("eq_kill"));
    let stem_share = if stems && st + eq > 0.0 { st / (st + eq) } else { 0.0 };
    let loop_share = (m.loops_per_min as f32 / m.actions_per_min.max(1.0) as f32 * 4.0).clamp(0.02, 0.3);
    let habit = match (a.genre.as_deref(), b.genre.as_deref()) {
        (Some(x), Some(y)) => super::greek::prior().technique(x, y),
        _ => None,
    };
    let (sung_a, sung_b) = (a.vocals((p.out_at - 4.0 * a.bar).max(0.0), 4.0).0 > 0.5, b.vocals(p.in_at, 4.0).0 > 0.5);
    let blend = c[2] * (1.0 - loop_share);
    let apart = c[0] + c[1] + c[2] + c[3] + 0.5 * c[4];
    let ramped = super::gap(a.bpm, b.bpm).abs() > super::TEMPO_CAP;
    let mut o: Vec<(Recipe, f32)> = Recipe::ALL
        .into_iter()
        .map(|r| {
            let w = match r {
                Recipe::BassSwap => blend * (1.0 - stem_share) * 0.6,
                Recipe::ShortEq => blend * (1.0 - stem_share) * 0.4 + c[1],
                Recipe::DrumsFirst => blend * stem_share * 0.6,
                Recipe::Acapella => blend * stem_share * if sung_b && !sung_a { 0.8 } else { 0.2 },
                Recipe::Filter => c[3] + if together { 0.0 } else { apart },
                Recipe::LoopOut => c[2] * loop_share,
                // Songs off one beat go by a cut on the 1 into B's drop, the echo's own odds halved: the
                // fade, filter and blend shares all went to the echo, and every apart pair was thrown.
                Recipe::EchoThrow => c[4] * if together { 1.0 } else { 0.5 },
                // Apart, a quarter of the cuts roll into it and, with stems, a quarter ride a stem over it.
                // Songs on one beat within the tempo ride are blended: a cut between them read as a jump.
                // A cut is a rare choice: only its own learned share, tried after every blend and filter.
                Recipe::QuickCut => c[0] * if stems { 0.5 } else { 0.75 },
                Recipe::StemHandoff | Recipe::RollCut => c[0] * 0.25,
            };
            let (kind, need) = r.kind();
            let can = match r {
                // The owner hears Flow's echo as bad: no transition throws one.
                Recipe::EchoThrow => false,
                // Off one beat A is filtered out, B up under it at its own tempo, on any grid.
                Recipe::Filter => true,
                // A cut syncs nothing, so an unsure grid takes one too; a roll counts A's beats.
                // Past the tempo cap a pair meets only in a ramp; where both sing over every bar no ramp
                // holds, so a cut stays its last resort (tried after every blend and filter).
                Recipe::QuickCut | Recipe::StemHandoff => !together || ramped,
                Recipe::RollCut => heard && (!together || ramped),
                _ => together && heard,
            } && need.is_none_or(|s| !s || stems);
            let own = match habit {
                // A set that crosses by a cut or an echo is met by a filter out here.
                Some("cut" | "echo") => r == Recipe::Filter,
                Some("blend") => kind.blend(),
                _ => false,
            };
            let again = if last == Some(kind) { 0.5 } else { 1.0 };
            (r, if can { w.max(1e-3) * if own { 3.0 } else { 1.0 } * again } else { 0.0 })
        })
        .filter(|x| x.1 > 0.0)
        .collect();
    super::human::lean(super::human::habits(a, b, p, together), m, &mut o);
    o
}

/// The recipes in the order to try them: one drawn by its odds first (the pair's seed, so a replan keeps it),
/// then the rest by odds.
pub fn ranked(mut o: Vec<(Recipe, f32)>, seed: u64) -> Vec<(Recipe, f32)> {
    o.sort_by(|x, y| y.1.total_cmp(&x.1));
    let sum: f32 = o.iter().map(|x| x.1).sum();
    let mut s = seed | 1;
    let mut left = next(&mut s) * sum;
    if let Some(i) = o.iter().position(|x| {
        left -= x.1;
        left < 0.0
    }) {
        o[..=i].rotate_right(1);
    }
    o
}

/// One line on why the recipe: the pair's tempo gap, grids, stems, its odds and where its bars come from.
pub fn why(a: &Aura, b: &Aura, r: Recipe, w: f32, sum: f32, bars: (f64, f64), from: &str) -> String {
    format!(
        "{}: tempo gap {:.1}%, grids {:.2}/{:.2}, {}, odds {:.0}%, {}-{} bars ({from})",
        r.name(),
        gap(a.bpm, b.bpm).abs() * 100.0,
        a.confidence,
        b.confidence,
        if a.stems && b.stems { "stems" } else { "no stems" },
        100.0 * w / sum.max(1e-6),
        bars.0,
        bars.1
    )
}

/// Where in the window A's voice leaves and B's comes in, in bars: the cut, the throw, the fade or the swap.
pub fn marks(p: &Plan) -> (f64, f64) {
    match p.kind {
        k if k.cut() => (p.bars, p.bars),
        Kind::EchoOut => (0.0, super::heard_from(p)),
        Kind::FilterExit => ((p.bars * 0.6).round(), (p.bars * 0.6).round()),
        _ => (p.swap, p.swap),
    }
}

/// Whether `t` falls inside a sung line: the aligned lines when the words are timed (a beat before a line's end
/// is its end, as a swap on that bar line is heard), else two sung bars either side of it (the vocal stem's, or
/// the voice band's without stems).
pub fn mid_line(s: &Aura, lyrics: Option<&Index>, t: f64) -> bool {
    if let Some(ix) = lyrics.filter(|ix| ix.lines.iter().any(|l| l.t1 > l.t0)) {
        return super::points::mid_line_by(ix, t, (s.bar / f64::from(s.meter.max(1))).max(0.05));
    }
    let k = ((t - s.first) / s.bar.max(1e-3)).round();
    let sung = |i: f64| i >= 0.0 && s.bars.get(i as usize).is_some_and(|b| b.vocal > 0.5);
    sung(k - 1.0) && sung(k)
}

/// How many of the two songs the plan swaps inside a sung line of: 0 when A's voice leaves after its line and
/// B's is not heard from inside one.
pub fn mids(a: &Aura, b: &Aura, p: &Plan, lyrics: [Option<&Index>; 2]) -> u8 {
    let (out, inn) = marks(p);
    u8::from(mid_line(a, lyrics[0], p.out_at + out * a.bar)) + u8::from(mid_line(b, lyrics[1], p.in_at + inn * b.bar))
}

/// Whether the plan swaps on a line end or a gap in both songs.
pub fn clear(a: &Aura, b: &Aura, p: &Plan, lyrics: [Option<&Index>; 2]) -> bool {
    mids(a, b, p, lyrics) == 0
}

/// Moves a blend's bass swap to the bar learned C picks (`cmove`), then off any sung line; kept where
/// it was without the model or where C's bar lands mid-line more often than the rule's.
pub fn learned_swap(a: &Aura, b: &Aura, p: &mut Plan, lyrics: [Option<&Index>; 2]) {
    if !matches!(p.kind, Kind::LongBlend | Kind::VocalHandoff | Kind::DrumBridge | Kind::LoopBridge) {
        return;
    }
    let Some(s) = super::cmove::swap(a, b, p, p.swap) else { return };
    let mut q = Plan { swap: s, ..*p };
    place_swap(a, b, &mut q, lyrics);
    if mids(a, b, &q, lyrics) <= mids(a, b, p, lyrics) {
        *p = q;
    }
}

/// Moves a blend's bass swap to the 4-bar line nearest its own where neither song is mid-line, as a DJ waits
/// for the line to end; left where it was when none is.
pub fn place_swap(a: &Aura, b: &Aura, p: &mut Plan, lyrics: [Option<&Index>; 2]) {
    if !p.kind.blend() || p.kind == Kind::Fade {
        return;
    }
    // The swap falls inside the window: at its last bar line it was past a blend shortened under it.
    if p.swap >= p.bars {
        p.swap = (p.bars * 0.5).floor();
    }
    if clear(a, b, p, lyrics) {
        return;
    }
    let own = p.swap;
    // A short blend has one 4-bar line: any bar line in it may take the swap clear of the singing.
    let step = if p.bars <= 8.0 { 1.0 } else { 4.0 };
    let lines = (1..(p.bars / step).ceil() as usize).map(|k| k as f64 * step);
    let best = lines
        .filter(|&s| clear(a, b, &Plan { swap: s, ..*p }, lyrics))
        .min_by(|x, y| (x - own).abs().total_cmp(&(y - own).abs()));
    if let Some(s) = best {
        p.swap = s;
    }
}

/// Bars a crossing plan may move its exit or B's entry to find a line end or gap: one phrase.
pub const SEEK_BARS: i32 = 16;

/// Moves a plan crossing a sung line to the nearest exit of A, then entry into B, within a phrase where that
/// song is clear, 4-bar lines first; `ok` vets each move. Left where it was when none is.
pub fn seek_clear(a: &Aura, b: &Aura, p: &mut Plan, lyrics: [Option<&Index>; 2], ok: impl Fn(&Plan) -> bool) {
    let (out, inn) = marks(p);
    let mut ks: Vec<i32> = (-SEEK_BARS..=SEEK_BARS).filter(|&k| k != 0).collect();
    ks.sort_by_key(|&k| (k % 4 != 0, k.abs(), k < 0));
    for (side, ix) in lyrics.into_iter().enumerate() {
        let (s, at) = if side == 0 { (a, p.out_at + out * a.bar) } else { (b, p.in_at + inn * b.bar) };
        if !mid_line(s, ix, at) {
            continue;
        }
        let moved = ks.iter().map(|&k| {
            let mut q = *p;
            if side == 0 {
                q.out_at += f64::from(k) * a.bar
            } else {
                q.in_at += f64::from(k) * b.bar
            }
            // A blend's swap is placed again on the moved window's bar lines.
            place_swap(a, b, &mut q, lyrics);
            q
        });
        let mut hit = moved.filter(|q| {
            let (o, i) = marks(q);
            let t = if side == 0 { q.out_at + o * a.bar } else { q.in_at + i * b.bar };
            !mid_line(s, ix, t) && ok(q)
        });
        if let Some(q) = hit.next() {
            *p = q;
        }
    }
}

/// Controls moving and how many at once in the window, by the plan's lanes: each control changing in a bar is one
/// move, the most moving in one bar the peak.
pub fn busy(p: &Plan) -> (u32, usize) {
    let steps = 8.0;
    let n = (p.bars * steps).ceil().max(1.0) as usize;
    let vals = |m: &super::Moves| -> Vec<f32> {
        let mut v = vec![m.fade, m.filter, m.echo, f32::from(u8::from(m.looping)), m.roll as f32];
        // The EQ as the lanes set it, without the level trim that rides on the fader.
        let level = super::trim(m.fade).max(1e-3);
        v.extend(m.eq.iter().map(|s| s.iter().sum::<f32>() / level));
        v.extend(m.stems.iter().map(|s| s.iter().sum::<f32>()));
        v
    };
    let mut prev = vals(&super::moves(p, 0.0));
    let mut bar_moving = vec![false; prev.len()];
    let (mut moves, mut peak) = (0u32, 0usize);
    for i in 1..=n {
        let now = vals(&super::moves(p, i as f64 / steps));
        for (k, (x, y)) in now.iter().zip(&prev).enumerate() {
            bar_moving[k] |= (x - y).abs() > 0.01;
        }
        prev = now;
        if i % steps as usize == 0 || i == n {
            let c = bar_moving.iter().filter(|&&x| x).count();
            moves += c as u32;
            peak = peak.max(c);
            bar_moving.iter_mut().for_each(|x| *x = false);
        }
    }
    (moves, peak)
}

/// Controls a DJ moves at once at most, and the most moves a minute a window of [`PACE_FROM`] bars or more
/// makes: real mixes move about 30 a minute, Flow's ran up to 128.
pub const AT_ONCE: usize = 3;
pub const PACE_MOST: f64 = 48.0;
pub const PACE_FROM: f64 = 8.0;

/// Whether a plan keeps a DJ's pace: at most [`AT_ONCE`] controls in a bar, a long window under [`PACE_MOST`].
pub fn paced(a: &Aura, p: &Plan) -> bool {
    let (moves, peak) = busy(p);
    let minute = f64::from(moves) * 60.0 / (p.bars * a.bar).max(1e-3);
    peak <= AT_ONCE && (p.bars < PACE_FROM || minute <= PACE_MOST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blends_run_by_genre_and_tempo() {
        let a = |genre: Option<&str>, bpm: f64| Aura {
            genre: genre.map(Into::into),
            bpm,
            bar: 240.0 / bpm,
            ..super::super::timing::tests::bare(240.0)
        };
        let house = a(Some("house"), 124.0);
        assert_eq!(blend_bars(&house, &house).0, (8.0, 16.0));
        let trap = a(Some("trap"), 140.0);
        assert_eq!(blend_bars(&trap, &trap).0.1, 8.0);
        let slow = a(None, 104.0);
        assert!(blend_bars(&slow, &slow).0.1 <= 8.0);
    }

    /// Each kind's lanes move at most three controls in a bar on the blends Flow plays, with or without stems.
    #[test]
    fn lanes_move_three_controls_at_most() {
        let a = Aura { bpm: 124.0, bar: 240.0 / 124.0, stems: true, ..super::super::timing::tests::bare(240.0) };
        for kind in [Kind::LongBlend, Kind::EchoOut, Kind::FilterExit, Kind::DrumBridge, Kind::Fade] {
            for (stems, n) in [false, true].into_iter().flat_map(|s| [4.0, 8.0, 16.0, 32.0].map(|n| (s, n))) {
                let p = Plan { bars: n, stems, swap: (n * 0.5).floor(), ..super::super::shape(&a, &a, kind, &mut 3) };
                let (moves, peak) = busy(&p);
                let minute = f64::from(moves) * 60.0 / (n * a.bar);
                assert!(peak <= AT_ONCE, "{kind:?} stems {stems} over {n}: {peak} at once");
                assert!(n < PACE_FROM || minute <= PACE_MOST, "{kind:?} stems {stems} over {n}: {minute:.0} a minute");
            }
        }
    }

    /// A pair off one beat is filtered out more often than it is cut, and never echoed out.
    #[test]
    fn apart_pairs_filter_out_more_than_they_cut_and_never_echo() {
        let a = Aura { bpm: 100.0, bar: 2.4, ..super::super::timing::tests::bare(240.0) };
        let b = Aura { bpm: 140.0, bar: 240.0 / 140.0, ..a.clone() };
        let p = super::super::shape(&a, &b, Kind::LongBlend, &mut 3);
        let o = odds(&a, &b, &p, false, true, None);
        let w = |r: Recipe| o.iter().find(|x| x.0 == r).map_or(0.0, |x| x.1);
        assert!(w(Recipe::Filter) > w(Recipe::QuickCut), "{o:?}");
        assert_eq!(w(Recipe::EchoThrow), 0.0, "{o:?}");
    }

    /// Vradia at 102 into Sandra at 93.1, 8.7% apart and cut: sung lines crossed at the planned bars move to the
    /// nearest line end within a phrase, for A's exit and B's entry both.
    #[test]
    fn far_cut_leaves_and_enters_on_a_line_end() {
        let song = |bpm: f64, gap: usize| {
            let bar = 240.0 / bpm;
            let at = |i: usize| super::super::Bar {
                energy: 0.6,
                bass: 0.5,
                bright: 0.5,
                vocal: if i % 8 == gap { 0.1 } else { 0.8 },
            };
            Aura {
                bpm,
                bar,
                grid: true,
                bars: (0..96).map(at).collect(),
                ..super::super::timing::tests::bare(96.0 * bar)
            }
        };
        let (a, b) = (song(102.0, 5), song(93.1, 6));
        let mut p = Plan {
            out_at: 40.0 * a.bar,
            in_at: 8.0 * b.bar,
            bars: 4.0,
            ..super::super::shape(&a, &b, Kind::DropCut, &mut 3)
        };
        assert_eq!(mids(&a, &b, &p, [None, None]), 2);
        seek_clear(&a, &b, &mut p, [None, None], |_| true);
        assert!(clear(&a, &b, &p, [None, None]), "out {:.1} in {:.1}", p.out_at / a.bar, p.in_at / b.bar);
        assert!(
            (p.out_at / a.bar - 40.0).abs() <= f64::from(SEEK_BARS)
                && (p.in_at / b.bar - 8.0).abs() <= f64::from(SEEK_BARS)
        );
        let mut q = Plan { out_at: 40.0 * a.bar, ..p };
        seek_clear(&a, &b, &mut q, [None, None], |_| false);
        assert_eq!(q.out_at, 40.0 * a.bar);
    }

    /// The log's NANA at 97 into Aftoktonia at 97.1: 'long blend over 4 bars, bass swap at bar 5'. A blend runs
    /// eight bars at least, and its swap falls inside it.
    #[test]
    fn blends_run_eight_bars_with_the_swap_inside() {
        let a = Aura { bpm: 97.0, bar: 240.0 / 97.0, grid: true, ..super::super::timing::tests::bare(197.0) };
        let b = Aura { bpm: 97.1, bar: 240.0 / 97.1, ..a.clone() };
        assert_eq!(least(&a), 8.0);
        assert!(blend_bars(&a, &b).0.0 >= 8.0);
        assert_eq!(bars(Recipe::ShortEq, blend_bars(&a, &b).0, least(&a)), (8.0, 8.0));
        let mut p = Plan { bars: 4.0, swap: 4.0, ..super::super::shape(&a, &b, Kind::LongBlend, &mut 3) };
        place_swap(&a, &b, &mut p, [None, None]);
        assert!(p.swap < p.bars && p.swap >= 1.0, "swap at bar {} of {}", p.swap + 1.0, p.bars);
    }
}
