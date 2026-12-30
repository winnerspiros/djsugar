//! Joins and the player's planner: a song's map heard as Flow hears a deck, Flow's plan for a pair turned into a
//! join with its reason and how safe it is, and a join planned in a set laid over Flow's plan when the set plays.

use djsugar_engine::phrases::Phrase;
use djsugar_engine::songmap::{SOFT_VOICE, SongMap};

use super::chem::{self, Bend, Curves, Join, LANES, POINTS, Style, Tempo};
use super::set::Pick;
use crate::flow::{self, Aura, Edge, Kind, Plan};

/// The lengths a window snaps to.
pub const LENGTHS: [u32; 4] = [4, 8, 16, 32];
/// A tempo bent more than this share of the first's is heard.
const FAR_STRETCH: f32 = 6.0;

/// How safe a join is, said in a word with the reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    Good,
    Ok,
    Risky,
}

impl Grade {
    pub fn name(self) -> &'static str {
        match self {
            Self::Good => "GOOD",
            Self::Ok => "OK",
            Self::Risky => "RISKY",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quality {
    pub grade: Grade,
    pub why: String,
}

/// A join the planner chose, with why.
#[derive(Clone, Debug, PartialEq)]
pub struct Auto {
    pub join: Join,
    pub why: String,
    pub kind: Kind,
}

fn edge(bars: &[flow::Bar], end: bool) -> Edge {
    let Some(outer) = bars.first() else { return Edge::Ambient };
    let n = bars.len() as f32;
    let mean = |f: fn(&flow::Bar) -> f32| bars.iter().map(f).sum::<f32>() / n;
    if outer.energy > 0.7 && (end || outer.bass > 0.3) {
        Edge::Cold
    } else if mean(|b| b.vocal) > 0.5 {
        Edge::Vocal
    } else if mean(|b| b.energy) < 0.3 || mean(|b| b.bass) < 0.2 {
        Edge::Ambient
    } else {
        Edge::Beat
    }
}

/// A song as Flow hears it, from its map: the bars' levels, bass, brightness and singing, its sections as phrases.
pub fn aura(m: &SongMap, genre: Option<&str>) -> Aura {
    let loudest = f32::from(m.bars.iter().map(|b| b.level).max().unwrap_or(1).max(1));
    let bars: Vec<flow::Bar> = m
        .bars
        .iter()
        .map(|b| flow::Bar {
            energy: f32::from(b.level) / loudest,
            bass: f32::from(b.bands[0]) / 100.0,
            bright: f32::from(b.bands[2]) / 100.0,
            vocal: f32::from(b.vocal) / 100.0,
        })
        .collect();
    let rev: Vec<flow::Bar> = bars.iter().rev().take(4).copied().collect();
    Aura {
        bpm: f64::from(m.bpm),
        grid: !m.guessed && m.bpm > 0.0,
        confidence: 0.9,
        key: m.key.map(|k| sugar_analysis::Key { tonic: k.tonic, minor: k.minor }),
        bar: m.bar_seconds(),
        meter: 4,
        first: m.downbeat,
        length: m.duration,
        intro: edge(&bars[..bars.len().min(4)], false),
        outro: edge(&rev, true),
        bars,
        phrases: m
            .sections
            .iter()
            .map(|s| Phrase { start: s.start, kind: s.kind, energy: s.energy.clamp(1, 10) })
            .collect(),
        lufs: m.loudness,
        genre: genre.filter(|g| !g.is_empty()).map(str::to_lowercase),
        stems: false,
    }
}

/// The way across a plan of Flow's is, by its kind and what it does to the first song's bass.
fn style_of(p: &Plan) -> Style {
    match p.kind {
        Kind::LongBlend | Kind::Fade | Kind::DrumBridge => {
            let low = |bar: f64| flow::moves(p, bar.clamp(0.0, p.bars)).eq[0][0];
            let swapped = p.swap > 0.0 && p.swap < p.bars && low(p.swap - 0.5) - low(p.swap + 0.5) > 0.6;
            if swapped { Style::BassSwap } else { Style::Blend }
        }
        Kind::VocalHandoff => Style::StemSwap,
        Kind::FilterExit => Style::FilterSweep,
        Kind::LoopBridge => Style::LoopOut,
        Kind::EchoOut => Style::EchoOut,
        Kind::DropCut | Kind::PowerCut | Kind::RollBuild => Style::Cut,
        Kind::Brake | Kind::Spinback => Style::Brake,
    }
}

/// The kind of Flow's plans a way across is played as.
pub fn kind_of(s: Style) -> Kind {
    match s {
        Style::Blend | Style::BassSwap | Style::Decide => Kind::LongBlend,
        Style::FilterSweep => Kind::FilterExit,
        Style::EchoOut => Kind::EchoOut,
        Style::LoopOut => Kind::LoopBridge,
        Style::Cut => Kind::DropCut,
        Style::Brake => Kind::Brake,
        Style::StemSwap => Kind::VocalHandoff,
    }
}

/// The nearest of `steps` to `x`.
pub fn nearest(steps: &[u32], x: f64) -> u32 {
    steps.iter().copied().min_by(|a, b| (f64::from(*a) - x).abs().total_cmp(&(f64::from(*b) - x).abs())).unwrap_or(1)
}

/// A plan's moves at each point of its window, as a join's lanes.
fn sampled(p: &Plan, step: bool) -> Curves {
    let mut c = Curves::FLAT;
    c.bend = [if step { Bend::Step } else { Bend::Smooth }; LANES.len()];
    let pc = |v: f32| (v.clamp(0.0, 1.0) * 100.0).round() as u8;
    for k in 0..POINTS {
        let m = flow::moves(p, p.bars * k as f64 / (POINTS - 1) as f64);
        let faders = flow::crossfader(m.fade);
        for side in 0..2 {
            c.pts[0][side][k] = pc(faders[side] * m.faders[side]);
            for band in 0..3 {
                c.pts[1 + band][side][k] = pc(m.eq[side][band]);
            }
            c.pts[5][side][k] = pc(m.stems[side][..3].iter().sum::<f32>() / 3.0);
            c.pts[6][side][k] = pc(m.stems[side][3]);
        }
        c.pts[4][0][k] = pc((m.filter + 1.0) * 0.5);
        c.pts[4][1][k] = 50;
    }
    c
}

/// Flow's plan for a pair as a join, the window snapped to the bars a DJ counts in.
pub fn join_of(p: &Plan, ma: &SongMap, mb: &SongMap) -> Join {
    let style = style_of(p);
    let bars = match style {
        Style::Cut | Style::Brake => 1,
        Style::EchoOut => nearest(&[1, 2, 4, 8], p.bars),
        _ => nearest(&LENGTHS, p.bars),
    };
    let last = |m: &SongMap| (m.bars.len() as u32).saturating_sub(1);
    let mut j = Join::new(ma.bar_at(p.out_at).min(last(ma)), mb.bar_at(p.in_at).min(last(mb)), bars, style);
    j.shift = p.shift;
    j.curves = Some(sampled(p, !style.overlaps()));
    j
}

/// The section of `m` bar `bar` is in, as a word.
pub fn part(m: &SongMap, bar: u32) -> &'static str {
    m.sections.iter().rev().find(|s| s.bar <= bar).map_or("start", |s| s.kind.name())
}

/// The join in a line: how long, which way, from which part into which, the keys and the tempo.
pub fn reason(j: &Join, ma: &SongMap, mb: &SongMap) -> String {
    let way = match j.style {
        Style::Cut | Style::Brake | Style::Decide => j.style.name().to_string(),
        s => format!("{}-bar {}", j.bars, s.name()),
    };
    let key = |m: &SongMap, s: i32| m.key.map_or("-".into(), |k| k.transpose(s).wheel());
    let shift = if j.shift != 0 { format!(" (shifted {:+})", j.shift) } else { String::new() };
    let tempo =
        if (ma.bpm - mb.bpm).abs() >= 0.5 { format!(", {:.0} > {:.0} BPM", ma.bpm, mb.bpm) } else { String::new() };
    format!(
        "{way} from the {} into the {}: {} > {}{shift}{tempo}",
        part(ma, j.out_bar),
        part(mb, j.in_bar + j.bars.min(8)),
        key(ma, 0),
        key(mb, i32::from(j.shift))
    )
}

/// How safe a join is: what is risky first (keys clashing or voices meeting while both play, a far stretch, a
/// window past a song's end), then what is only fair.
pub fn quality(j: &Join, ma: &SongMap, mb: &SongMap) -> Quality {
    let mut risky = Vec::new();
    let mut fair = Vec::new();
    let both = j.style.overlaps();
    let key = chem::key_move(ma.key, mb.key.map(|k| k.transpose(i32::from(j.shift)))).1;
    if both && key < 0.3 {
        risky.push("keys clash while both play".to_string());
    } else if both && key < 0.6 {
        fair.push("keys only near".to_string());
    }
    let (_, stretch, _) = chem::tempo(ma.bpm, mb.bpm);
    if stretch.abs() > FAR_STRETCH && j.tempo != Tempo::Jump && j.style != Style::Cut {
        risky.push(format!("tempo bent {stretch:+.0}%"));
    } else if stretch.abs() > 3.0 {
        fair.push(format!("tempo bent {stretch:+.0}%"));
    }
    let sung = |m: &SongMap, from: u32| {
        (from..from + j.bars).filter(|&k| m.bars.get(k as usize).is_some_and(|b| b.forward >= SOFT_VOICE)).count()
    };
    if both && j.style != Style::StemSwap && sung(ma, j.out_bar) > 0 && sung(mb, j.in_bar) > 0 {
        risky.push("both sing at once".into());
    }
    if j.out_bar + j.bars > ma.bars.len() as u32 {
        risky.push("the first song ends inside the window".into());
    }
    let phrase = |m: &SongMap, bar: u32| bar == 0 || m.sections.iter().any(|s| s.bar.abs_diff(bar) <= 1);
    if !phrase(ma, j.out_bar) || !phrase(mb, j.in_bar) {
        fair.push("off the phrase".into());
    }
    if j.style == Style::Decide {
        fair.push("left to the automix".into());
    }
    let (grade, why) = match (risky.is_empty(), fair.is_empty()) {
        (false, _) => (Grade::Risky, risky.join(", ")),
        (true, false) => (Grade::Ok, fair.join(", ")),
        _ => (Grade::Good, "on the phrase, keys and tempo agree".into()),
    };
    Quality { grade, why }
}

/// Flow's own join from `a` to `b`, `last` the way the join before went; none without both maps heard.
pub fn auto(a: &Pick, b: &Pick, last: Option<Kind>) -> Option<Auto> {
    let (ma, mb) = (a.map.as_deref()?, b.map.as_deref()?);
    if ma.guessed || mb.guessed || ma.bars.len() < 16 || mb.bars.len() < 16 {
        return None;
    }
    let (xa, xb) = (aura(ma, Some(&a.traits.genre)), aura(mb, Some(&b.traits.genre)));
    let p = flow::plan(&xa, &xb, last, flow::seed(&a.song.path, &b.song.path), &flow::Known::default());
    let join = join_of(&p, ma, mb);
    Some(Auto { why: reason(&join, ma, mb), join, kind: p.kind })
}

/// Flow's plan for the decks with a set's planned join laid over it: the points, window, way and key shift the
/// DJ chose; the moves that belonged to another way are dropped.
pub fn steer(p: &Plan, j: &Join, ma: &SongMap, mb: &SongMap) -> Plan {
    let kind = kind_of(j.style);
    let at = |m: &SongMap, bar: u32, or: f64| m.bars.get(bar as usize).map_or(or, |b| b.start);
    let (out_at, in_at) = (at(ma, j.out_bar, p.out_at), at(mb, j.in_bar, p.in_at));
    let bars = f64::from(j.bars.max(1));
    let mut q = Plan { kind, out_at, in_at, bars, swap: (bars * 0.5).floor(), shift: j.shift, ..*p };
    if kind != p.kind {
        q = Plan {
            trigger: None,
            pad: None,
            fx: None,
            station: None,
            pattern: None,
            layers: [None; flow::compose::MAX_EXTRA],
            loop_move: None,
            ride: None,
            ..q
        };
    }
    q.looped = (kind == Kind::LoopBridge).then(|| p.looped.unwrap_or((out_at, out_at + ma.bar_seconds())));
    q.stems = p.stems || j.style == Style::StemSwap;
    q
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::chem::{Lane, Traits};
    use crate::prepare::set::Song;
    use std::sync::Arc;

    fn pick(i: usize) -> Pick {
        let m = crate::sugar::prepare::made_map(i);
        Pick {
            song: Song::new(&format!("/m/{i}.mp3"), "a", &format!("t{i}")),
            traits: Traits::of(&m, "a", None),
            seconds: m.duration,
            map: Some(Arc::new(m)),
        }
    }

    #[test]
    fn the_planner_joins_two_mapped_songs_on_their_bars_with_a_reason() {
        let (a, b) = (pick(3), pick(4));
        let got = auto(&a, &b, None).expect("both are mapped");
        let (ma, mb) = (a.map.as_deref().unwrap(), b.map.as_deref().unwrap());
        assert!(got.join.out_bar < ma.bars.len() as u32 && got.join.in_bar < mb.bars.len() as u32, "{:?}", got.join);
        assert!(got.join.bars == 1 || [1, 2, 4, 8, 16, 32].contains(&got.join.bars), "{:?}", got.join);
        assert!(got.why.contains(" > "), "the keys are told: {}", got.why);
        assert!(!got.join.hand, "the planner's own is not the DJ's");
        assert_eq!(auto(&a, &b, None), Some(got), "the same pair plans the same way");
    }

    #[test]
    fn a_planned_join_steers_the_players_plan_onto_its_bars_and_way() {
        let (a, b) = (pick(3), pick(4));
        let (ma, mb) = (a.map.as_deref().unwrap(), b.map.as_deref().unwrap());
        let p = flow::plan(&aura(ma, None), &aura(mb, None), None, 7, &flow::Known::default());
        let mut j = Join::new(40, 8, 16, Style::EchoOut);
        j.shift = 1;
        let q = steer(&p, &j, ma, mb);
        assert_eq!((q.kind, q.bars, q.shift), (Kind::EchoOut, 16.0, 1));
        assert!((q.out_at - ma.bars[40].start).abs() < 1e-9 && (q.in_at - mb.bars[8].start).abs() < 1e-9);
        let back = join_of(&q, ma, mb);
        assert_eq!((back.out_bar, back.in_bar, back.style), (40, 8, Style::EchoOut));
    }

    #[test]
    fn a_clash_while_both_play_is_risky_and_a_clean_cut_is_not() {
        let (a, b) = (pick(3), pick(4));
        let (ma, mut mb) = (a.map.as_deref().unwrap().clone(), b.map.as_deref().unwrap().clone());
        mb.key = ma.key.map(|k| k.transpose(6));
        mb.bpm = ma.bpm;
        let blend = Join::new(ma.sections[6].bar, 0, 8, Style::Blend);
        let q = quality(&blend, &ma, &mb);
        assert_eq!(q.grade, Grade::Risky, "{q:?}");
        assert!(q.why.contains("keys clash"), "{q:?}");
        let cut = Join::new(ma.sections[7].bar, 0, 1, Style::Cut);
        assert_ne!(quality(&cut, &ma, &mb).grade, Grade::Risky);
    }

    #[test]
    fn a_plans_moves_become_the_joins_lanes() {
        let (a, b) = (pick(3), pick(4));
        let (ma, mb) = (a.map.as_deref().unwrap(), b.map.as_deref().unwrap());
        let p = Plan { bars: 16.0, ..flow::plan(&aura(ma, None), &aura(mb, None), None, 3, &flow::Known::default()) };
        let c = sampled(&p, false);
        let vol = |side: usize, t: f32| c.at(Lane::Volume, side, t);
        assert!(vol(1, 1.0) > vol(1, 0.0), "the second comes up: {:?}", c.pts[0]);
        assert!(vol(0, 0.0) >= vol(0, 1.0), "the first goes down: {:?}", c.pts[0]);
    }
}
