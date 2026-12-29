//! How likely a DJ puts an effect on this seam, given the two songs and the moment: a small logistic model fit on
//! the decoded DJ mixes (`flow-train/data/fx_rate.json`, `flow-train/scripts/fxrate_fit.py`), with no effect a real
//! option. When the file does not ship (it lost to the global rate on held-out DJs), the global rate holds.

use std::sync::OnceLock;

use super::fx::Family;
use super::{Aura, Kind, Plan};

/// The fitted default.
pub const DEFAULT: &str = include_str!("../../../../flow-train/data/fx_rate.json");

/// The model's inputs in the trainer's order (`NAMES` in fxrate_fit.py).
const NAMES: [&str; 17] = [
    "genre_dnb",
    "genre_bass",
    "genre_trance",
    "genre_techno",
    "genre_house",
    "genre_disco",
    "genre_pop",
    "tempo",
    "key_known",
    "key",
    "sung_known",
    "sung",
    "dead",
    "lift",
    "bars",
    "out",
    "in",
];

/// Genre groups as the trainer folds a mix's tags, in its order; anything else is `other`.
const GROUPS: [&[&str]; 7] = [
    &["drum", "dnb", "jungle"],
    &["dubstep", "bass", "trap", "grime"],
    &["trance", "psy", "hardstyle"],
    &["techno", "minimal", "industrial", "acid"],
    &["house", "garage"],
    &["disco", "funk", "soul", "nu"],
    &["pop", "hip", "rap", "r&b", "reggae", "latin", "greek", "laiko", "afro", "amapiano"],
];

/// What a plan puts on its seam, as the rate counts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// A plain blend, fade or cut.
    Nothing,
    Filter,
    /// A reverb wash or other thrown tail.
    Wash,
    Loop,
    /// Echoes: out of Flow, never drawn.
    Echo,
    /// Anything else: crushes, chops, stops, patterns, scenes, risers.
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FxRate {
    /// Whether the model beat the global rate on held-out DJs; else only `base` is used.
    pub ship: bool,
    /// The global share of seams with an effect.
    pub base: f64,
    /// Of the seams with an effect, the share that was a filter (the rest thrown tails).
    pub filter_share: f64,
    bias: f64,
    weights: [f64; NAMES.len()],
    pub source: String,
}

impl FxRate {
    /// Reads the JSON; anything missing leaves the model off and the rate global.
    pub fn parse(text: &str) -> FxRate {
        let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let mut weights = [0.0; NAMES.len()];
        for (w, n) in weights.iter_mut().zip(NAMES) {
            *w = v["weights"][n].as_f64().unwrap_or(0.0);
        }
        let base = v["base_rate"].as_f64().unwrap_or(0.06).clamp(1e-3, 0.999);
        FxRate {
            ship: v["ship"].as_bool().unwrap_or(false) && v["weights"].is_object(),
            base,
            filter_share: v["filter_share"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0),
            bias: v["bias"].as_f64().unwrap_or((base / (1.0 - base)).ln()),
            weights,
            source: v["source"].as_str().unwrap_or_default().to_string(),
        }
    }

    /// The owner's file in the app's folder if there is one, else the default.
    pub fn load() -> FxRate {
        let own = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("flow_fx_rate.json")).ok());
        FxRate::parse(own.as_deref().unwrap_or(DEFAULT))
    }

    /// The chance a DJ puts any effect on a seam like this one.
    pub fn effect(&self, x: &[f64; NAMES.len()]) -> f64 {
        if !self.ship {
            return self.base;
        }
        let z = self.bias + self.weights.iter().zip(x).map(|(w, v)| w * v).sum::<f64>();
        1.0 / (1.0 + (-z.clamp(-30.0, 30.0)).exp())
    }

    /// The chance of `m` on a seam whose effect chance is `e`. Filters and tails split it as the decode did;
    /// loops and the rest, which the seam decode does not read, take the move prior's global share against
    /// filters; echoes get none.
    pub fn odds(&self, m: Move, e: f64) -> f64 {
        let prior = super::move_prior::get();
        let filter = prior.rate(&["filter"]).max(1e-3);
        let tails = e * (1.0 - self.filter_share);
        match m {
            Move::Nothing => 1.0 - e,
            Move::Filter => e * self.filter_share,
            // Thrown tails were echoes in the decode; with echoes out of Flow a wash is what throws one.
            Move::Wash => tails,
            Move::Loop => e * self.filter_share * (prior.loops_per_min / filter).min(1.0),
            Move::Other => e * prior.innovation,
            Move::Echo => 0.0,
        }
    }
}

/// The rate Flow plays by, loaded once.
pub fn get() -> &'static FxRate {
    static R: OnceLock<FxRate> = OnceLock::new();
    R.get_or_init(FxRate::load)
}

fn group(genre: Option<&str>) -> Option<usize> {
    let g = genre?.to_lowercase();
    GROUPS.iter().position(|ws| ws.iter().any(|w| g.contains(w)))
}

/// A song's level over `bars` bars from `secs`, in dB.
fn level(s: &Aura, secs: f64, bars: f64) -> Option<f64> {
    let from = ((secs - s.first) / s.bar.max(1e-3)).floor().max(0.0) as usize;
    let span: Vec<f32> = s.bars.iter().skip(from).take(bars.max(1.0) as usize).map(|b| b.energy).collect();
    (!span.is_empty()).then(|| 20.0 * (f64::from(span.iter().sum::<f32>()) / span.len() as f64).max(1e-4).log10())
}

/// The seam's inputs as the trainer reads them: genre, tempo gap, key distance, singing over the seam, how far
/// A's level falls over it (a dead outro), how far B lifts it, its length and where in each song it sits.
pub fn seam(a: &Aura, b: &Aura, p: &Plan) -> [f64; NAMES.len()] {
    let mut x = [0.0; NAMES.len()];
    if let Some(g) = group(a.genre.as_deref().or(b.genre.as_deref())) {
        x[g] = 1.0;
    }
    let r = (a.bpm / b.bpm.max(1e-3)).max(1e-6).log2().abs();
    x[7] = r.min((r - 1.0).abs()).min(0.1) * 10.0;
    if a.key.is_some() && b.key.is_some() {
        x[8] = 1.0;
        x[9] = f64::from(crate::automix::key_steps(a.key, b.key)).min(6.0) / 6.0;
    }
    let bars = p.bars.max(1.0);
    let sung = a.vocals(p.out_at, bars).1.max(b.vocals(p.in_at, bars).1) as f64;
    (x[10], x[11]) = (1.0, (sung / bars).min(1.0));
    let before = level(a, p.out_at - 16.0 * a.bar, 16.0);
    let fall = before.zip(level(a, p.out_at, bars)).map_or(0.0, |(x, y)| x - y);
    let lift = before.zip(level(b, p.in_at, bars)).map_or(0.0, |(x, y)| y - x);
    x[12] = fall.clamp(-12.0, 12.0) / 6.0;
    x[13] = lift.clamp(-12.0, 12.0) / 6.0;
    x[14] = bars.log2() / 4.0;
    x[15] = (p.out_at / a.length.max(1.0)).clamp(0.0, 1.0);
    x[16] = (p.in_at / b.length.max(1.0)).clamp(0.0, 1.0);
    x
}

/// What a plan puts on its seam: its kind's own move first, then its effect, scene, pattern or loop layer.
pub fn of(p: &Plan) -> Move {
    let family = |f: Family| match f {
        Family::Swirl | Family::Motion => Move::Filter,
        Family::Wash => Move::Wash,
        Family::Delay => Move::Echo,
        Family::Stutter => Move::Loop,
        _ => Move::Other,
    };
    match p.kind {
        Kind::EchoOut => return Move::Echo,
        Kind::FilterExit => return Move::Filter,
        Kind::LoopBridge | Kind::RollBuild => return Move::Loop,
        Kind::Brake | Kind::Spinback => return Move::Other,
        _ => {}
    }
    if let Some(f) = p.fx {
        return family(f.info().family);
    }
    if let Some(s) = p.station {
        return family(super::fx::scene_family(s.scene));
    }
    if p.loop_move.is_some() {
        return Move::Loop;
    }
    if p.pattern.is_some() || p.pad.is_some() {
        return Move::Other;
    }
    Move::Nothing
}

/// How far a plan off the draw falls behind: a seam drawn bare keeps its effects out, one drawn with an effect
/// its bare plans, unless nothing else holds.
const OFF_DRAW: f64 = 2.5;

/// Where a uniform draw `u` puts this plan: whether the seam gets an effect is drawn at the learned chance for
/// it (`u` below it), so how often Flow reaches for one follows the songs; which effect, by its share of that
/// chance (log). The second value is how much likelier the seam makes the move than the global rate (log).
pub fn prior(a: &Aura, b: &Aura, p: &Plan, u: f64) -> (f32, f32) {
    let r = get();
    let m = of(p);
    let e = r.effect(&seam(a, b, p));
    let (here, all) = (r.odds(m, e), r.odds(m, r.base));
    let ln = |v: f64| v.max(1e-4).ln();
    let drawn = u < e;
    let score = match (m == Move::Nothing, drawn) {
        (true, false) => 0.0,
        (true, true) => -OFF_DRAW,
        (false, true) => ln(here / e.max(1e-6)),
        (false, false) => ln(here / e.max(1e-6)) - OFF_DRAW,
    };
    (score as f32, (ln(here) - ln(all)) as f32)
}

/// A uniform draw in 0..1 from a seed: one per pair, so each replan of a pair draws alike.
pub fn draw(seed: u64) -> f64 {
    (seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 11) as f64 / (1u64 << 53) as f64
}

/// How the seam moves the global chance of an effect: above 1 where DJs reach for one more, below where less.
pub fn lift(a: &Aura, b: &Aura, p: &Plan) -> f64 {
    let r = get();
    r.effect(&seam(a, b, p)) / r.base
}

/// No echo, and no wash over a voice: a reverb over singing smears the words.
pub fn allowed(a: &Aura, b: &Aura, p: &Plan) -> bool {
    match of(p) {
        Move::Echo => p.kind == Kind::EchoOut,
        Move::Wash => {
            let Some(f) = p.fx.filter(|f| f.info().family == Family::Wash) else { return true };
            let (s, at) = if f.next { (b, p.in_at) } else { (a, p.out_at) };
            s.vocals(at + f.at * s.bar, (f.beats / 4.0).max(1.0)).0 <= 0.5
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_model_reads_and_moves_with_the_seam() {
        let r = FxRate::parse(DEFAULT);
        assert!(r.ship, "{}", r.source);
        assert!(r.base > 0.01 && r.base < 0.2 && r.filter_share > 0.5);
        let mut x = [0.0; NAMES.len()];
        x[14] = 1.0;
        let short = r.effect(&x);
        x[14] = 1.5;
        assert!(r.effect(&x) > short, "longer overlaps carry more effects");
        // Odds over every move a seam can carry stay a share.
        let all = [Move::Nothing, Move::Filter, Move::Wash, Move::Loop, Move::Other, Move::Echo];
        let sum: f64 = all.iter().map(|&m| r.odds(m, short)).sum();
        assert!(sum > 0.9 && sum < 1.1, "{sum}");
        assert_eq!(r.odds(Move::Echo, 0.5), 0.0);
        // The draw puts an effect on a share of seams near the learned chance.
        let e = 0.3;
        let n = (0..2000).filter(|&k| draw(k) < e).count();
        assert!((n as f64 / 2000.0 - e).abs() < 0.04, "{n}");
        // No file: the global rate on every seam.
        let off = FxRate::parse("{}");
        assert!(!off.ship && (off.effect(&x) - off.base).abs() < 1e-12);
    }
}
