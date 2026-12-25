//! Flow's transition AI: every candidate mix of a pair (each family, window, mix points on phrases, tempo and
//! key route, stems, curve shape, lyric moves), a feature vector each, a linear scorer whose weights start at the
//! research priors and learn online by Thompson sampling from how each mix went, kept on disk.

use std::sync::{Mutex, OnceLock};

use djsugar_engine::phrases::PhraseKind;

use super::lyrics::{Action, ActionKind};
use super::{Aura, Curve, Kind, Plan, TEMPO_CAP, fit, gap, next, priors, shape, tempo_and_key};

/// What a choice is made with besides the pair: the mix before, a skip's moment, the lyric moves found.
pub struct Ctx<'a> {
    pub last: Option<Kind>,
    /// Seconds into the first song a skip or tap asks for a mix from its next downbeat.
    pub at: Option<f64>,
    pub lyric: &'a [Action],
}

const NF: usize = 21;
/// Feature names, for the weights file and the log.
const NAMES: [&str; NF] = [
    "bias",
    "tempo_close",
    "tempo_left",
    "key_clash",
    "vocal_clash",
    "energy_jump",
    "drop_align",
    "section_fit",
    "overlap_fit",
    "genre_style",
    "recency",
    "beat_confidence",
    "bold",
    "stems",
    "bend",
    "shift",
    "lyric",
    "style_apart",
    "cut_prior",
    "shaky_grid",
    "rare",
];
/// Starting weights: the research's priors (cookbook, genres, heard sets), not rules; learning moves them.
const PRIOR: [f32; NF] =
    [0.0, 0.6, -3.0, -1.2, -1.5, -0.6, 0.6, 0.5, 0.6, 1.5, -1.2, 0.5, 0.2, 0.2, -0.4, -0.2, 1.2, -0.8, 1.0, -0.8, -1.0];
/// How sure the priors are, as a variance per weight: wide enough that mixes differ.
const PRIOR_VAR: f32 = 0.04;
/// Seconds after a mix within which a skip counts against it.
pub const SKIP_SECS: f64 = 30.0;

type Features = [f32; NF];

/// The scorer: a mean and precision per weight (a diagonal Gaussian over a linear model).
#[derive(Clone, Debug)]
pub struct Brain {
    mean: Features,
    prec: Features,
    /// Recent mixes' families, newest last.
    recent: Vec<Kind>,
    /// Recent decisions: id, family, features; the one under way and when its mix ended.
    made: Vec<(u32, Kind, Features)>,
    pending: Option<(u32, Features, Option<std::time::Instant>)>,
    ids: u32,
}

impl Default for Brain {
    fn default() -> Self {
        Self { mean: PRIOR, prec: [1.0 / PRIOR_VAR; NF], recent: Vec::new(), made: Vec::new(), pending: None, ids: 0 }
    }
}

/// How a mix went, from the listener.
#[allow(dead_code, reason = "likes, thumbs and volume arrive with the Flow UI")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    /// The mix played out; judged good once [`SKIP_SECS`] pass without a skip.
    Through,
    /// Skipped soon after, or the listener took the decks over mid-mix.
    Skip,
    TakeOver,
    Like,
    /// Thumbs up or down.
    Thumbs(bool),
    /// The listener turned it down (negative) or up, as a fraction.
    Volume(f32),
}

impl Brain {
    fn load() -> Self {
        let mut b = Self::default();
        let Some(dir) = crate::store::dir() else { return b };
        // Weights trained offline (T9) start the model; the learned file then refines it.
        for (file, learned) in [("flow_scorer.weights", false), ("flow_bandit.tsv", true)] {
            let Ok(text) = std::fs::read_to_string(dir.join(file)) else { continue };
            for line in text.lines() {
                let mut f = line.split('\t');
                let (Some(name), Some(m)) = (f.next(), f.next().and_then(|v| v.parse::<f32>().ok())) else { continue };
                let Some(i) = NAMES.iter().position(|n| *n == name) else { continue };
                b.mean[i] = m;
                if let Some(p) = f.next().and_then(|v| v.parse::<f32>().ok()).filter(|_| learned) {
                    b.prec[i] = p.max(1e-3);
                }
            }
        }
        if dir.join("flow_scorer.onnx").exists() {
            crate::log::note("flow: flow_scorer.onnx is there; scoring stays linear until its runner lands");
        }
        b
    }

    fn save(&self) {
        let Some(dir) = crate::store::dir() else { return };
        let text: String = (0..NF).map(|i| format!("{}\t{}\t{}\n", NAMES[i], self.mean[i], self.prec[i])).collect();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("flow_bandit.tsv"), text);
    }

    /// Weights drawn from the posterior, so the choice explores where it is unsure.
    fn sample(&self, seed: &mut u64) -> Features {
        let mut w = self.mean;
        for (i, w) in w.iter_mut().enumerate() {
            // A sum of uniforms is near normal enough for exploring.
            let z = (0..4).map(|_| next(seed)).sum::<f32>() - 2.0;
            *w += z * 1.7 / self.prec[i].sqrt();
        }
        w
    }

    /// Learns from a reward in -1 to 1 on a decision's features.
    fn update(&mut self, x: &Features, reward: f32) {
        let pred: f32 = self.mean.iter().zip(x).map(|(w, v)| w * v).sum::<f32>().tanh();
        let err = reward - pred;
        for i in 0..NF {
            self.prec[i] += x[i] * x[i];
            self.mean[i] += x[i] * err / self.prec[i];
        }
    }

    fn judge(&mut self, o: Outcome) {
        // A mix that played through earns its reward once the skip window passes.
        if let Some((_, x, Some(end))) = self.pending
            && crate::clock::elapsed(end).as_secs_f64() >= SKIP_SECS
        {
            self.update(&x, 1.0);
            self.pending = None;
        }
        let Some((id, x, end)) = self.pending else { return };
        let reward = match o {
            Outcome::Through => {
                self.pending = Some((id, x, end.or_else(|| Some(crate::clock::now()))));
                return;
            }
            Outcome::Skip | Outcome::TakeOver => -1.0,
            Outcome::Like | Outcome::Thumbs(true) => 1.0,
            Outcome::Thumbs(false) => -1.0,
            Outcome::Volume(v) => v.clamp(-1.0, 1.0),
        };
        self.update(&x, reward);
        if !matches!(o, Outcome::Volume(_)) {
            self.pending = None;
        }
        self.save();
    }
}

fn brain() -> &'static Mutex<Brain> {
    static B: OnceLock<Mutex<Brain>> = OnceLock::new();
    B.get_or_init(|| Mutex::new(Brain::load()))
}

/// A planned mix starts: it becomes the decision judged next.
pub fn begun(id: u32) {
    let Ok(mut b) = brain().lock() else { return };
    b.judge(Outcome::Through);
    if let Some((_, x, Some(_))) = b.pending.take() {
        b.update(&x, 1.0);
        b.save();
    }
    if let Some(&(_, k, x)) = b.made.iter().find(|(i, _, _)| *i == id) {
        b.pending = Some((id, x, None));
        b.recent.push(k);
        let n = b.recent.len();
        b.recent.drain(..n.saturating_sub(8));
    }
}

/// How the mix under way, or the one just over, went.
pub fn outcome(o: Outcome) {
    if let Ok(mut b) = brain().lock() {
        b.judge(o);
    }
}

/// The best plan for the pair, logged with the runners-up.
pub fn choose(a: &Aura, b: &Aura, ctx: &Ctx, mut seed: u64) -> Plan {
    let Ok(mut br) = brain().lock() else { return shape(a, b, Kind::Fade, &mut seed) };
    choose_with(&mut br, a, b, ctx, seed)
}

fn choose_with(br: &mut Brain, a: &Aura, b: &Aura, ctx: &Ctx, mut seed: u64) -> Plan {
    let w = br.sample(&mut seed);
    let mut scored: Vec<(f32, Plan, Features)> = candidates(a, b, ctx, &mut seed)
        .into_iter()
        .filter(|(p, _)| safe(a, b, p))
        .map(|(p, lyric)| {
            let x = features(a, b, &p, ctx, &br.recent, lyric);
            (w.iter().zip(&x).map(|(w, v)| w * v).sum(), p, x)
        })
        .collect();
    scored.sort_by(|x, y| y.0.total_cmp(&x.0));
    let Some(&(_, mut best, x)) = scored.first() else { return shape(a, b, Kind::Fade, &mut seed) };
    br.ids = br.ids.wrapping_add(1);
    best.id = br.ids;
    br.made.push((best.id, best.kind, x));
    let n = br.made.len();
    br.made.drain(..n.saturating_sub(16));
    let top: Vec<String> =
        scored.iter().take(3).map(|(s, p, _)| format!("{} {}b {:.2}", p.kind.name(), p.bars, s)).collect();
    crate::log::note(&format!("flow: {} candidates, top: {}", scored.len(), top.join(" | ")));
    best
}

/// Hard limits only: a grid for beat-matched plans, the window inside the song, never cutting A mid-word.
fn safe(a: &Aura, b: &Aura, p: &Plan) -> bool {
    if !p.kind.free() && (!a.grid || !b.grid) {
        return false;
    }
    if p.out_at < 0.0 || p.out_at + p.bars * a.bar > a.length + 1e-6 || p.in_at < 0.0 || p.in_at >= b.length {
        return false;
    }
    if p.rate.iter().any(|r| r.abs() > TEMPO_CAP) {
        return false;
    }
    // A cut ends A at the window's end: not while it sings.
    let end = p.out_at + p.bars * a.bar;
    !(p.kind.cut() && a.vocals(end - a.bar * 0.5, 1.0).0 > 0.5)
}

/// Every candidate: family x window x mix points x tempo and key route x stems x curve, plus the lyric moves.
fn candidates(a: &Aura, b: &Aura, ctx: &Ctx, seed: &mut u64) -> Vec<(Plan, f32)> {
    let prior = priors::of(a.genre.as_deref()).or_else(|| priors::of(b.genre.as_deref()));
    let median = f64::from(prior.map_or(16.0, |g| g.overlap));
    let downbeat =
        ctx.at.map(|at| if a.grid { a.first + ((at - a.first) / a.bar).ceil().max(0.0) * a.bar } else { at });
    // Mix points on A: phrase lines in its last half, else the end; a skip's next downbeat.
    let mut outs: Vec<Option<f64>> = vec![None];
    if downbeat.is_none() {
        outs.extend(a.phrases.iter().map(|p| p.start).filter(|&s| s > a.length * 0.5).map(Some));
        outs.extend(
            a.phrases.iter().map(|p| a.phrase_end(p.start)).filter(|&s| s > a.length * 0.5 && s < a.length).map(Some),
        );
    }
    let mut ins = vec![None, Some(b.first)];
    ins.extend(
        b.phrases.iter().filter(|p| p.kind != PhraseKind::Outro && p.start < b.length * 0.5).map(|p| Some(p.start)),
    );
    let mut out = Vec::new();
    for kind in Kind::ALL {
        let base = shape(a, b, kind, seed);
        for &o in &outs {
            let o = downbeat.or(o);
            // Lengths around the genre's median, sampled in octaves, and the family's own.
            let mut lens = vec![base.bars];
            for _ in 0..2 {
                let z = (next(seed) + next(seed) - 1.0) * 1.5;
                lens.push((median * 2f64.powf(f64::from(z))).round().clamp(1.0, 64.0));
            }
            if downbeat.is_some() {
                lens.retain(|&l| l <= 8.0);
                lens.push(2.0);
            }
            for &bars in &lens {
                for &i in &ins {
                    for route in 0..4u8 {
                        let mut p = base;
                        p.bars = bars;
                        if let Some(o) = o {
                            p.out_at = o;
                        }
                        p.in_at = match i {
                            None => base.in_at,
                            Some(s) if kind.cut() => s - bars * b.bar,
                            Some(s) => s,
                        };
                        p.in_at = p.in_at.max(0.0);
                        p.stems = a.stems && b.stems && route & 1 == 0;
                        tempo_and_key(a, b, &mut p, true, route & 2 == 0);
                        p.curve = Curve {
                            fade_mid: 0.3 + next(seed) * 0.4,
                            filter: 0.5 + next(seed) * 0.45,
                            echo: 0.4 + next(seed) * 0.45,
                            beats: f64::from(1u8 << (next(seed) * 3.0) as u8),
                        };
                        fit(a, b, &mut p);
                        out.push((p, 0.0));
                    }
                }
            }
        }
    }
    for l in ctx.lyric {
        out.extend(lyric_plan(a, b, l, seed).map(|p| (p, l.conf)));
    }
    out
}

/// A lyric move as a plan: its window ends where A hands over, B landing on its cue.
fn lyric_plan(a: &Aura, b: &Aura, l: &Action, seed: &mut u64) -> Option<Plan> {
    let kind = match l.kind {
        ActionKind::WordBridge => Kind::RollBuild,
        ActionKind::AnswerCut | ActionKind::RefrainSwap => Kind::DropCut,
        ActionKind::EchoThrow => Kind::EchoOut,
        ActionKind::AcapellaTease | ActionKind::DoubleVocal => Kind::VocalHandoff,
    };
    let mut p = shape(a, b, kind, seed);
    let bars = ((l.a_switch - l.a_from) / a.bar).ceil().max(1.0);
    p.bars = bars;
    p.out_at = l.a_switch - bars * a.bar;
    p.in_at = if kind.cut() { l.b_cue - bars * b.bar } else { l.b_cue };
    if p.out_at < 0.0 || p.in_at < 0.0 {
        return None;
    }
    p.double_vocal = l.kind == ActionKind::DoubleVocal;
    fit(a, b, &mut p);
    Some(p)
}

/// The bar of a song at its `secs`.
fn bar_at(s: &Aura, secs: f64) -> Option<&super::Bar> {
    s.bars.get(((secs - s.first) / s.bar).floor().max(0.0) as usize)
}

fn on_line(s: &Aura, secs: f64) -> bool {
    (secs - s.first).abs() < 0.05
        || s.phrases.iter().any(|p| (p.start - secs).abs() < 0.05 || (s.phrase_end(p.start) - secs).abs() < 0.05)
}

fn features(a: &Aura, b: &Aura, p: &Plan, ctx: &Ctx, recent: &[Kind], lyric: f32) -> Features {
    let k = p.kind;
    let matched = !k.free() && !k.cut();
    let g = gap(a.bpm, b.bpm);
    let met = if p.rate == [0.0; 2] { g.abs() } else { 0.0 };
    let steps = |shift: i8| {
        let bk = b.key.map(|k| sugar_analysis::Key {
            tonic: (i16::from(k.tonic) + i16::from(shift)).rem_euclid(12) as u8,
            minor: k.minor,
        });
        if a.key.is_none() || b.key.is_none() { 0.0 } else { crate::automix::key_steps(a.key, bk) as f32 / 6.0 }
    };
    let end = p.out_at + p.bars * a.bar;
    let b_full = p.in_at + p.bars * b.bar;
    let (av, _) = a.vocals(p.out_at, p.bars);
    let (bv, _) = b.vocals(p.in_at, p.bars);
    let ea = bar_at(a, end - a.bar).map_or(0.5, |x| x.energy);
    let eb = bar_at(b, b_full).map_or(0.5, |x| x.energy);
    let drop = b.phrase(PhraseKind::Drop, false).map(|d| d.start);
    let drop_align = drop.is_some_and(|d| (d - b_full).abs() < b.bar * 1.01);
    let prior = |s: &Aura| priors::of(s.genre.as_deref());
    let style = |i: usize| {
        let v: Vec<f32> = [prior(a), prior(b)].into_iter().flatten().map(|g| g.family[i]).collect();
        if v.is_empty() { 1.0 / Kind::ALL.len() as f32 } else { v.iter().sum::<f32>() / v.len() as f32 }
    };
    let median = prior(a).or(prior(b)).map_or(16.0, |g| g.overlap).max(1.0);
    let cut_prior = prior(a).or(prior(b)).map_or(0.15, |g| g.cut);
    let key_w = prior(a).or(prior(b)).map_or(0.5, |g| g.key);
    let vocal_w = prior(a).or(prior(b)).map_or(0.5, |g| g.vocal);
    let recency: f32 = recent
        .iter()
        .rev()
        .chain(ctx.last.as_ref())
        .enumerate()
        .filter(|(_, r)| **r == k)
        .map(|(i, _)| 0.7f32.powi(i as i32))
        .sum();
    let apart =
        (a.brightness() - b.brightness()).abs() + if a.genre.is_some() && a.genre != b.genre { 0.5 } else { 0.0 };
    let conf = a.confidence.min(b.confidence);
    let n = Kind::ALL.len() as f32;
    [
        1.0,
        if matched { (-(g.abs() as f32) / 0.04).exp() } else { 0.0 },
        if matched { (met as f32 * 10.0).min(3.0) } else { 0.0 },
        if k.drums_only() { 0.0 } else { steps(p.shift) * key_w * 2.0 },
        if p.double_vocal || k.cut() || (p.stems && k == Kind::VocalHandoff) { 0.0 } else { av * bv * (0.5 + vocal_w) },
        (ea - eb).abs(),
        f32::from(u8::from(drop_align && k.cut())),
        (f32::from(u8::from(on_line(a, p.out_at))) + f32::from(u8::from(on_line(b, p.in_at)))) * 0.5,
        -((p.bars as f32 / median).log2().abs() / 4.0).min(1.0),
        style(k.index()) * n * 0.5,
        recency,
        if matched { conf } else { 0.0 },
        f32::from(u8::from(k.bold())) * super::BOLDNESS,
        f32::from(u8::from(p.stems)),
        (p.rate[0].abs() + p.rate[1].abs()) as f32 * 10.0,
        f32::from(p.shift.unsigned_abs()) / 2.0,
        lyric,
        if matched && p.bars > 8.0 { apart.min(1.5) } else { 0.0 },
        if k.cut() { cut_prior * 3.0 } else { 0.0 },
        if matched { 1.0 - conf } else { 0.0 },
        f32::from(u8::from(matches!(k, Kind::Brake | Kind::Spinback | Kind::PowerCut))),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_moves_the_weights_and_skips_count_against() {
        let mut b = Brain::default();
        let mut x = [0.0; NF];
        x[0] = 1.0;
        x[12] = 1.0;
        let before = b.mean[12];
        b.update(&x, -1.0);
        assert!(b.mean[12] < before && b.prec[12] > 1.0 / PRIOR_VAR);
        b.pending = Some((1, x, None));
        b.judge(Outcome::Like);
        assert!(b.pending.is_none());
    }

    #[test]
    fn names_match_the_priors() {
        assert_eq!(NAMES.len(), PRIOR.len());
    }
}
