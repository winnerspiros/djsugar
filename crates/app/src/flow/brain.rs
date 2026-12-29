//! Flow's transition AI: every candidate mix of a pair (each family, window, mix points on phrases, tempo and
//! key route, stems, curve shape, lyric moves), a feature vector each, a linear scorer whose weights start at the
//! research priors and learn online by Thompson sampling from how each mix went, kept on disk.

use std::sync::{Mutex, OnceLock};

use djsugar_engine::phrases::PhraseKind;

use djsugar_engine::scratch::techniques;

use super::compose::{self, Budget, IX_NF, Layer, Move};
use super::craft::Recipe;
use super::fx::{self, Family, Target};
use super::lyrics::{Action, ActionKind};
use super::pads;
use super::tempo_and_key;
use super::{Act, Aura, Curve, Kind, Known, Plan, Scratch, ScratchFrom, TEMPO_CAP, fit, gap, next, priors, shape};

/// What a choice is made with besides the pair: the mix before, a skip's moment, the lyric moves found.
pub struct Ctx<'a> {
    pub last: Option<Kind>,
    /// Seconds into the first song a skip or tap asks for a mix from its next downbeat.
    pub at: Option<f64>,
    pub lyric: &'a [Action],
    pub known: &'a Known<'a>,
}

/// The features before the effect and pattern ones.
const BASE: usize = 36;
const NF: usize = BASE + FX_NF + IX_NF + SOFT_NF;
/// The penalties of [`soft`].
const SOFT_NF: usize = 2;
const FX_NF: usize = 48;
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
    "alike_blend",
    "apart_cut",
    "picked_long",
    "lyric_theme",
    "scratch",
    "form",
    "pad",
    "echo_ring",
    "echo_tail",
    "echo_time",
    "hype_tease",
    "vocal_out",
    "rewind",
    "double_drop",
    "hype_spacing",
    "fx",
    "fx_wash",
    "fx_swirl",
    "fx_delay",
    "fx_crush",
    "fx_chop",
    "fx_stop",
    "fx_stutter",
    "fx_motion",
    "fx_pitch",
    "fx_noise",
    "fx_wet",
    "fx_beats",
    "fx_rare",
    "fx_place",
    "fx_genre",
    "station",
    "pattern",
    "pat_density",
    "pat_beats",
    "pat_count",
    "pat_trade",
    "pat_hits",
    "pat_loop",
    "pat_chop",
    "pat_place",
    "loop",
    "loop_tone",
    "loop_glitch",
    "loop_roll",
    "loop_stutter",
    "loop_phrase",
    "loop_bars",
    "loop_rate",
    "loop_key",
    "loop_vocal",
    "loop_kick",
    "loop_place",
    "loop_stem",
    "loop_sweep",
    "loop_mixed",
    "loop_drop",
    "loop_grow",
    "loop_brake",
    "loop_stepped",
    "loop_follow",
    "stab_fit",
    "loop_sample",
    "layers_over_two",
    "layer_peak",
    "layer_mask",
    "layer_complement",
    "layer_chain",
    "layer_answer",
    "layer_vocal",
    "layer_section",
    "busy_room",
    "busy",
    "soft_no_grid",
    "soft_cut_sung",
];
/// Starting weights: the research's priors (cookbook, genres, heard sets), not rules; learning moves them.
const PRIOR: [f32; NF] = [
    0.0, 0.6, -3.0, -1.2, -1.5, -0.6, 0.6, 0.5, 0.6, 1.5, -1.2, 0.5, 0.2, 0.2, -0.4, -0.2, 1.2, -0.8, 1.0, -0.8, -1.0,
    0.6, 0.5, 0.3, 0.4, 0.1, 0.6, 0.5, 0.0, 0.0, 0.0, 0.4, 0.5, -0.2, 0.3, -0.8,
    // Effects and patterns: sparing (heard.md), washes and echo outs most, the rare ones a little against.
    -0.4, 0.3, 0.15, 0.2, -0.1, -0.1, -0.1, -0.2, -0.2, -0.3, -0.05, -0.3, 0.0, -0.5, 0.5, 0.5, -0.2, -0.4, -0.2, -0.2,
    -0.2, 0.1, 0.0, 0.0, -0.1, 0.4,
    // Loops by what they sound like: rolls and long loops are common tools, a buzz and a brake rare spice.
    -0.3, -0.3, -0.2, 0.2, 0.0, 0.1, 0.2, 0.0, 0.4, -0.1, 0.0, 0.4, 0.1, 0.0, -0.1, 0.3, 0.0, -0.4, 0.1, 0.0, 0.5,
    // Looping the captured sample rather than a deck: newer, a little against until heard.
    -0.2,
    // Layers together: one or two moves the norm (heard.md), masking and singing against, pairs that suit for.
    -0.35, -0.4, -0.8, 0.6, 0.3, 0.4, -0.6, 0.4, 0.5, -0.3,
    // Former hard rules, now penalties the bandit may soften where they turn out fine. A cut while A sings: real
    // DJs hard-cut over tonal bars in 5% of 121 heard seams (16.5% elsewhere); -2.0 is where Flow's own share of
    // cuts with both songs singing comes out at that 5% (1 of 19 seeds; -1.5 gave 5, -1.33 gave 10).
    -2.5, -2.0,
];
/// How much the offline network's score counts beside the linear one.
const NET_SHARE: f32 = 0.5;
/// How much the real-DJ technique prior (log P of family and length) counts on every candidate. 0 until the
/// technique model beats the majority class on held-out mixes (odj `technique_train.py` `ship`; now 36% vs 45%),
/// so meanwhile only the overlap model's lengths are used; 0.4 when it ships.
const TECH_SHARE: f32 = 0.0;
/// Weight of the learned effect rate's draw: whether this seam gets an effect, a loop or none, and which.
const RATE_SHARE: f32 = 1.0;
/// Weight on the real seams' prior over a plan's length for where it leaves A and enters B.
const IMITATE_SHARE: f32 = 0.25;
/// Weight of the learned planner's log share of the plan's exit and entry bars.
const LEARNED_SHARE: f32 = 0.15;
/// How sure the priors are, as a variance per weight: wide enough that mixes differ.
const PRIOR_VAR: f32 = 0.04;
/// Seconds after a mix within which a skip counts against it.
pub const SKIP_SECS: f64 = 30.0;
/// Draws from the remix menu for one layer of the family an in-song move wants, before that try is let go.
const WANT_DRAWS: usize = 48;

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
    /// How many layers programs carry, learned; and each recent decision's and the pending one's count.
    counts: compose::Counts,
    layered: Vec<(u32, usize, [f32; 2])>,
    pending_layers: Option<(usize, [f32; 2])>,
    /// How far bends go, learned within the safety caps: a tempo fraction and semitones, each a scale.
    bend: [f32; 2],
    /// The pair last planned and the family it got: a replan keeps it unless another is clearly better.
    kept: Option<(u64, Plan, f32)>,
}

impl Default for Brain {
    fn default() -> Self {
        Self {
            mean: PRIOR,
            prec: [1.0 / PRIOR_VAR; NF],
            recent: Vec::new(),
            made: Vec::new(),
            pending: None,
            ids: 0,
            counts: compose::Counts::PRIOR,
            layered: Vec::new(),
            pending_layers: None,
            bend: BEND_PRIOR,
            kept: None,
        }
    }
}

/// How a mix went, from the listener.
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
}

impl Brain {
    fn load() -> Self {
        let mut b = Self::default();
        let Some(dir) = crate::store::dir() else { return b };
        fetch_scorer();
        // Weights trained offline start the model (the fetched file, then one kept by hand); the learned file
        // then refines it.
        let fetched = scorer_dir().map(|d| (d.join("flow_scorer.weights"), false));
        let files =
            fetched.into_iter().chain([(dir.join("flow_scorer.weights"), false), (dir.join("flow_bandit.tsv"), true)]);
        for (file, learned) in files {
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            for line in text.lines() {
                let mut f = line.split('\t');
                let (Some(name), Some(m)) = (f.next(), f.next().and_then(|v| v.parse::<f32>().ok())) else { continue };
                if let Some(k) = BEND_NAMES.iter().position(|n| *n == name).filter(|_| learned) {
                    b.bend[k] = m.clamp(1e-3, BEND_SAFE[k]);
                    continue;
                }
                if let Some(k) = name.strip_prefix(COUNT).and_then(|k| k.parse::<usize>().ok()).filter(|_| learned) {
                    if let Some(c) = b.counts.0.get_mut(k) {
                        *c = m.max(0.05);
                    }
                    continue;
                }
                let Some(i) = NAMES.iter().position(|n| *n == name) else { continue };
                b.mean[i] = m;
                if let Some(p) = f.next().and_then(|v| v.parse::<f32>().ok()).filter(|_| learned) {
                    b.prec[i] = p.max(1e-3);
                }
            }
        }
        b
    }

    fn save(&self) {
        let Some(dir) = crate::store::dir() else { return };
        let mut text: String = (0..NF).map(|i| format!("{}\t{}\t{}\n", NAMES[i], self.mean[i], self.prec[i])).collect();
        for (n, v) in BEND_NAMES.iter().zip(self.bend) {
            text.push_str(&format!("{n}\t{v}\n"));
        }
        for (k, c) in self.counts.0.iter().enumerate() {
            text.push_str(&format!("{COUNT}{k}\t{c}\n"));
        }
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
        if let Some((n, used)) = self.pending_layers.take() {
            self.counts.learn(n, reward > 0.0);
            // A bend that went well pulls its scale towards how far it went; one that went badly pulls it in.
            for k in 0..2 {
                if used[k] > 0.0 {
                    let to = if reward > 0.0 { used[k] } else { used[k] * 0.5 };
                    self.bend[k] = (self.bend[k] + 0.2 * (to - self.bend[k])).clamp(1e-3, BEND_SAFE[k]);
                }
            }
        }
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
        };
        self.update(&x, reward);
        self.pending = None;
        self.save();
    }
}

/// Where the offline scorer's files are kept once fetched from the `npu` release.
fn scorer_dir() -> Option<std::path::PathBuf> {
    Some(djsugar_engine::cache::models_dir()?.join("flow"))
}

const SCORER_URL: &str = "https://github.com/winnerspiros/djsugar/releases/download/npu";

/// Fetches the offline scorer's network and weights once, on a thread of its own; a release without them is fine.
fn fetch_scorer() {
    let Some(dir) = scorer_dir() else { return };
    // Asked at most once a day while the release has none.
    let tried = dir.join("flow_scorer.tried");
    let recent = std::fs::metadata(&tried).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if cfg!(test) || dir.join("flow_scorer.trees").exists() || recent.is_some_and(|e| e.as_secs() < 86_400) {
        return;
    }
    let _ = std::thread::Builder::new().name("flow-scorer".into()).spawn(move || {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&tried, b"");
        for name in ["flow_scorer.trees", "flow_scorer.weights"] {
            let part = dir.join(format!("{name}.part"));
            let got = sugar_net::http::download(&format!("{SCORER_URL}/{name}"), &[], &part, None, 1, &|_, _| true);
            match got {
                Ok(_) => {
                    let _ = std::fs::rename(&part, dir.join(name));
                    crate::log::note(&format!("flow: {name} fetched"));
                }
                Err(_) => {
                    let _ = std::fs::remove_file(&part);
                }
            }
        }
    });
}

/// Inputs of the offline scorer (its FEATURES.md contract), one row per candidate.
pub const NET_IN: usize = 18;

/// The offline scorer: the fetched tree table where it reads, else the built-in one.
fn net() -> Option<&'static super::trees::Trees> {
    static NET: OnceLock<Option<super::trees::Trees>> = OnceLock::new();
    NET.get_or_init(|| {
        let fetched = scorer_dir().and_then(|d| std::fs::read(d.join("flow_scorer.trees")).ok());
        let t = fetched
            .and_then(|b| super::trees::Trees::parse(&b))
            .or_else(|| super::trees::Trees::parse(super::trees::BUILT_IN));
        t.filter(|t| t.features() == NET_IN)
    })
    .as_ref()
}

/// The 20 s before a plan's overlap on A and after its entry on B, read from the bars.
fn window(s: &Aura, from: f64, to: f64) -> Vec<super::Bar> {
    s.bars
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            let t = s.first + *i as f64 * s.bar;
            t >= from && t < to
        })
        .map(|(_, b)| *b)
        .collect()
}

/// The scorer's inputs for a plan, in its contract's order. The contract reads spectra; here they are read
/// from the bars' level, bass and brightness, so the spectral ones are only near theirs.
fn net_input(a: &Aura, b: &Aura, p: &Plan) -> [f32; NET_IN] {
    let wa = window(a, p.out_at - 20.0, p.out_at);
    let wb = window(b, p.in_at, p.in_at + 20.0);
    let med = |w: &[super::Bar], f: fn(&super::Bar) -> f32| {
        let mut v: Vec<f32> = w.iter().map(f).collect();
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.5)
    };
    let spread = |w: &[super::Bar]| {
        let mut v: Vec<f32> = w.iter().map(|b| b.energy).collect();
        v.sort_by(f32::total_cmp);
        let at = |q: f32| v.get(((v.len() as f32 - 1.0) * q).round().max(0.0) as usize).copied().unwrap_or(0.0);
        (at(0.9) - at(0.1)) * 20.0
    };
    let tempo = if a.bpm > 0.0 && b.bpm > 0.0 {
        [1.0, 2.0, 0.5].iter().map(|k| (b.bpm * k / a.bpm).log2().abs()).fold(f64::MAX, f64::min) as f32
    } else {
        1.0
    };
    let chroma = match crate::automix::key_steps(a.key, b.key) {
        _ if a.key.is_none() || b.key.is_none() => 0.6,
        s => 1.0 - s / 12.0,
    };
    let (la, lb) = (med(&wa, |x| x.energy) * 40.0, med(&wb, |x| x.energy) * 40.0);
    let (ba, bb) = (med(&wa, |x| x.bass) * 10.0 - 5.0, med(&wb, |x| x.bass) * 10.0 - 5.0);
    let (ha, hb) = (med(&wa, |x| x.bright) * 10.0 - 5.0, med(&wb, |x| x.bright) * 10.0 - 5.0);
    let (ca, cb) = (10.0 + med(&wa, |x| x.bright) * 2.0, 10.0 + med(&wb, |x| x.bright) * 2.0);
    [
        tempo,
        a.confidence.min(b.confidence) * 0.5,
        chroma,
        1.0 - chroma,
        lb - la,
        bb - ba,
        0.0,
        hb - ha,
        cb - ca,
        ((bb - ba).powi(2) + (hb - ha).powi(2)).sqrt() * 0.5,
        0.0,
        spread(&wb) - spread(&wa),
        ba,
        ha,
        ca,
        bb,
        hb,
        cb,
    ]
}

/// The offline scorer's P(a real DJ's transition) for each plan, 0 for all without it.
/// The scorer's inputs are heard from both songs' spectra where read, else from the bars.
fn net_scores(a: &Aura, b: &Aura, plans: &[&Plan], known: &super::Known) -> Vec<f32> {
    let Some(net) = net() else { return vec![0.0; plans.len()] };
    let heard = |p: &Plan| {
        let [Some(sa), Some(sb)] = known.sound else { return None };
        let (wa, wb) = (sa.window(p.out_at - 20.0, p.out_at)?, sb.window(p.in_at, p.in_at + 20.0)?);
        Some(super::sound::pair(&wa, &wb, (a.bpm, b.bpm), (a.confidence, b.confidence)))
    };
    plans.iter().map(|p| net.score(&heard(p).unwrap_or_else(|| net_input(a, b, p)))).collect()
}

fn brain() -> &'static Mutex<Brain> {
    // Under test each thread learns alone, so tests planning at once do not move each other's choices.
    #[cfg(test)]
    {
        thread_local! {
            static T: &'static Mutex<Brain> = Box::leak(Box::new(Mutex::new(Brain::load())));
        }
        T.with(|b| *b)
    }
    #[cfg(not(test))]
    {
        static B: OnceLock<Mutex<Brain>> = OnceLock::new();
        B.get_or_init(|| Mutex::new(Brain::load()))
    }
}

/// A planned mix starts: it becomes the decision judged next.
pub fn begun(id: u32) {
    super::taste::with(false, |t| t.begun(id));
    let Ok(mut b) = brain().lock() else { return };
    b.judge(Outcome::Through);
    if let Some((_, x, Some(_))) = b.pending.take() {
        b.update(&x, 1.0);
        b.save();
    }
    if let Some(&(_, k, x)) = b.made.iter().find(|(i, _, _)| *i == id) {
        b.pending = Some((id, x, None));
        b.pending_layers = b.layered.iter().find(|(i, ..)| *i == id).map(|&(_, n, u)| (n, u));
        b.recent.push(k);
        let n = b.recent.len();
        b.recent.drain(..n.saturating_sub(8));
    }
}

/// How the mix under way, or the one just over, went.
pub fn outcome(o: Outcome) {
    super::journal::outcome(&o);
    if let Ok(mut b) = brain().lock() {
        thumbs(&mut b);
        b.judge(o);
    }
}

/// The listener's thumbs on the last transition, given since last asked.
fn thumbs(b: &mut Brain) {
    for r in super::feedback::take() {
        b.judge(Outcome::Thumbs(r > 0.0));
    }
}

/// An echo's ring drawn around the priors; how each went is learned through the `echo_*` features.
fn echo_fx(seed: &mut u64) -> super::EchoFx {
    let p = super::EchoFx::PRIOR;
    let mut around = |v: f32, by: f32| v * (1.0 + (next(seed) * 2.0 - 1.0) * by);
    let lo = around(p.throw[0], 0.3);
    let hi = around(p.throw[1], 0.2).max(lo);
    let (freeze, release) = (around(p.freeze, 0.06).max(hi), around(p.release, 0.4));
    let (fall, ease, ring) = (around(p.fall as f32, 0.5), around(p.ease as f32, 0.5), around(p.ring as f32, 0.5));
    let delay = p.delay * 2f64.powi((next(seed) * 3.0) as i32 - 1);
    let cap = super::EchoFx::MOST;
    super::EchoFx {
        throw: [lo.min(cap), hi.min(cap)],
        freeze: freeze.min(cap),
        fall: f64::from(fall),
        ease: f64::from(ease),
        release: release.min(cap),
        ring: f64::from(ring),
        delay,
    }
}

/// The best plan for the pair, logged with the runners-up.
pub fn choose(a: &Aura, b: &Aura, ctx: &Ctx, mut seed: u64) -> Plan {
    let Ok(mut br) = brain().lock() else { return shape(a, b, Kind::Fade, &mut seed) };
    choose_with(&mut br, a, b, ctx, seed)
}

fn choose_with(br: &mut Brain, a: &Aura, b: &Aura, ctx: &Ctx, mut seed: u64) -> Plan {
    // The pair's own seed names it: each replan of one pair is seeded alike.
    let pair_key = pair_of(a, b) ^ seed;
    thumbs(br);
    // A song played near whole has one exit and nothing to weigh: no candidate is scored for it.
    if ctx.at.is_none() && (whole(a) || whole(b)) {
        let p = fallback(a, b, ctx, &mut seed);
        crate::log::note(&format!(
            "flow: craft played whole: {} on A's line at {:.0} s",
            compose::describe(&p),
            p.out_at
        ));
        return p;
    }
    let w = br.sample(&mut seed);
    let pair = Pair::of(ctx);
    let fine = |p: &Plan| {
        !super::throws_echo(p)
            && safe_as(a, b, p, ctx.at.is_some())
            && in_time(a, b, p)
            && timed(a, b, p, ctx)
            && (!p.stems || ctx.known.stems_pace.is_none_or(|v| super::stems_in_time(a, b, p, ctx.known.played.now, v)))
            && super::fx_rate::allowed(a, b, p)
    };
    let pool: Vec<(Plan, f32)> = candidates(a, b, ctx, &mut seed)
        .into_iter()
        .filter(|(p, _)| fine(p))
        .map(|(mut p, l)| {
            super::craft::place_swap(a, b, &mut p, ctx.known.lyrics);
            super::craft::seek_clear(a, b, &mut p, ctx.known.lyrics, fine);
            (p, l)
        })
        .collect();
    let recipe = pick(a, b, ctx, pair_key, &pool);
    let [sa, sb] = ctx.known.structure;
    let (la, lb) = (super::learned::points(a, sa, false), super::learned::points(b, sb, true));
    let mut scored: Vec<(f32, Plan, Features)> = pool
        .into_iter()
        .filter(|(p, _)| match &recipe {
            Some((r, bars, _, need)) => r.fits(p, *bars) && super::craft::mids(a, b, p, ctx.known.lyrics) <= *need,
            None if ctx.at.is_some() => fast(a, b, p),
            None => plain(a, b, p, false),
        })
        .map(|(p, lyric)| {
            let x = features(a, b, &p, ctx, &pair, &br.recent, lyric);
            let s: f32 = w.iter().zip(&x).map(|(w, v)| w * v).sum();
            (
                s - TIMING_SHARE * super::timing::in_cost(b, p.in_at)
                    + PLACE_SHARE * placed(a, b, &p, ctx)
                    + soon(a, b, &p, ctx)
                    + LEARNED_SHARE
                        * (super::learned::at(a, la.as_deref(), p.out_at)
                            + super::learned::at(b, lb.as_deref(), p.in_at)),
                p,
                x,
            )
        })
        .collect();
    let plans: Vec<&Plan> = scored.iter().map(|s| &s.1).collect();
    let net = net_scores(a, b, &plans, ctx.known);
    let rate_draw = super::fx_rate::draw(pair_key);
    for (s, n) in scored.iter_mut().zip(net) {
        s.0 += NET_SHARE * n;
        if TECH_SHARE > 0.0 {
            s.0 += TECH_SHARE * super::technique::prior(a, b, &s.1);
        }
        s.0 += IMITATE_SHARE * super::imitate::prior(a, b, &s.1);
        s.0 += RATE_SHARE * super::fx_rate::prior(a, b, &s.1, rate_draw).0;
    }
    let last = super::seamplan::memory().lock().map_or(None, |m| m.last.filter(|_| ctx.last.is_some()));
    let now = super::taste::now();
    super::taste::with(false, |t| {
        for s in scored.iter_mut() {
            s.0 += SHAPE_SHARE * t.lean(a, b, &s.1, now);
        }
    });
    for s in scored.iter_mut() {
        if !super::seamplan::clean(a, b, &s.1) {
            s.0 -= UNCLEAN;
        }
    }
    scored.sort_by(|x, y| y.0.total_cmp(&x.0));
    if let [Some(sa), Some(sb)] = ctx.known.sound {
        super::critic::rerank([&sa.heard, &sb.heard], a, b, &mut scored);
    }
    compose_top(br, (a, b, ctx), (&pair, &w), &mut scored, &mut seed);
    // The plain mix is played bare: no layer rides on it.
    scored.retain(|(_, p, _)| p.layers.iter().all(Option::is_none));
    let replan = br.kept.is_some_and(|(k, ..)| k == pair_key);
    if let Some((_, held, s)) = br.kept.filter(|(k, ..)| *k == pair_key) {
        keep_family(&mut scored, held.kind);
        // A replan never trades the plan it holds for a worse one: the clock moving on dropped stem plans.
        if scored.first().is_none_or(|t| t.0 < s) && fine(&held) {
            scored.insert(0, (s, held, features(a, b, &held, ctx, &pair, &br.recent, 0.0)));
        }
    } else {
        super::seamplan::vary(&mut scored, last);
    }
    // The best of the first few within the pace a DJ keeps, else the best.
    if let Some(i) = scored.iter().take(PACE_LOOK).position(|s| super::craft::paced(a, &s.1)) {
        scored[..=i].rotate_right(1);
    }
    if let (Some(at), Some((_, best, _))) = (ctx.at, scored.first()) {
        let r = Recipe::of(best).map_or("plain mix", Recipe::name);
        let n = ((best.out_at - at) / a.bar.max(1e-3)).max(0.0).ceil();
        crate::log::note(&format!("hand pick: fast {r} in {n} bars, {} bars long", best.bars));
    }
    let Some(&(score, mut best, x)) = scored.first() else {
        let p = fallback(a, b, ctx, &mut seed);
        crate::log::note(&format!("flow: craft fallback {}: no candidate held", compose::describe(&p)));
        exit_note(a, &p, ctx.known.played);
        return p;
    };
    if x[HYPE..HYPE + 4].iter().any(|&v| v != 0.0) {
        super::audience::hyped();
    }
    // C, the learned move model, places the swap; the rule's stays if C's breaks a hard rule.
    let rule = best;
    super::craft::learned_swap(a, b, &mut best, ctx.known.lyrics);
    if !fine(&best) {
        best = rule;
    }
    br.kept = Some((pair_key, best, score));
    br.ids = br.ids.wrapping_add(1);
    flange(a, b, &mut best, &fine, pair_key, &mut seed);
    best.id = br.ids;
    super::taste::with(false, |t| t.planned(best.id, a, b, &best));
    br.made.push((best.id, best.kind, x));
    br.layered.push((best.id, best.layers.iter().flatten().count(), bend_used(&best)));
    let n = br.layered.len();
    br.layered.drain(..n.saturating_sub(16));
    super::lanes::keep(&best);
    if !replan && let Ok(mut m) = super::seamplan::memory().lock() {
        let sh = super::seamplan::Shape::of(&best);
        m.last = Some(sh);
        let real = !super::seamplan::novel(&best);
        if real {
            m.real += 1
        } else {
            m.novel += 1
        }
        log::info!(
            "flow shape: {} ({}), novel {} of {}",
            sh.name(),
            if real { "real" } else { "new" },
            m.novel,
            m.real + m.novel
        );
    }
    let n = br.made.len();
    br.made.drain(..n.saturating_sub(16));
    let top: Vec<String> =
        scored.iter().take(3).map(|(s, p, _)| format!("{} {:.2}", compose::describe(p), s)).collect();
    crate::log::note(&format!("flow: {} candidates, top: {}", scored.len(), top.join(" | ")));
    let (moves, peak) = super::craft::busy(&best);
    let clear = if super::craft::clear(a, b, &best, ctx.known.lyrics) { "on a line end or gap" } else { "mid-line" };
    let why = recipe.map_or_else(|| "plain: no recipe has a plan here".to_string(), |r| r.2);
    crate::log::note(&format!("flow: craft {why}; swap {clear}, {moves} moves, {peak} at once"));
    exit_note(a, &best, ctx.known.played);
    best
}

/// Logs where A is left and why: after the chorus the arc chose by its form, else the setting's share of it.
fn exit_note(a: &Aura, p: &Plan, played: super::timing::Played) {
    let mmss = |t: f64| format!("{}:{:02}", (t / 60.0) as u32, (t % 60.0) as u32);
    let why = if played.hook > 0.0 && p.out_at + 1e-3 >= played.hook {
        format!("after the chorus the arc chose at {}, on a phrase line", mmss(played.hook))
    } else if played.hook > 0.0 {
        let share = (p.out_at - played.entered) / (a.length - played.entered).max(1e-3);
        format!("before the chorus the arc chose at {}, {:.0}% of it played", mmss(played.hook), share * 100.0)
    } else {
        format!("no chorus map: {:.0}% of it played at least", played.least() * 100.0)
    };
    crate::log::note(&format!("flow exit: A at {} of {} ({why})", mmss(p.out_at), mmss(a.length)));
}

/// Plans looked through for one within the pace (see [`super::craft::paced`]).
const PACE_LOOK: usize = 32;

/// The bars a hand pick may wait for its spot, and the longest its mix runs.
const HAND_WAIT: f64 = 8.0;
const HAND_MOST: f64 = 4.0;
/// The fewest seconds a hand pick's mix runs.
const HAND_LEAST: f64 = 4.0;

/// A song picked by hand gets a fast mix: a short EQ blend when the two share a beat, else an echo throw, a
/// filter or a cut on the 1; never over [`HAND_MOST`] bars (a fallback echo when no blend spot holds).
fn fast(a: &Aura, b: &Aura, p: &Plan) -> bool {
    // A ramp needs its eight bars at least: a tapped song between tempos past the cap is filtered in.
    let close = gap(a.bpm, b.bpm).abs() <= TEMPO_CAP;
    let blend = together(a, b) && close && (!unheard(a, b) || near(a, b));
    // A cut was over in a second: a tapped song comes in over a few seconds at least.
    let ok = match Recipe::of(p) {
        Some(Recipe::ShortEq) => blend && !p.stems,
        Some(Recipe::Filter) => !blend,
        _ => false,
    };
    ok && p.bars <= HAND_MOST + 1e-6 && p.bars * a.bar >= HAND_LEAST - 1e-6
}

/// A hand pick's spot: each bar waited costs, a 4-bar line of A and a swap clear of the singing pay; nothing on
/// a planned mix.
fn soon(a: &Aura, b: &Aura, p: &Plan, ctx: &Ctx) -> f32 {
    let Some(at) = ctx.at else { return 0.0 };
    let wait = ((p.out_at - at) / a.bar.max(1e-3)).max(0.0);
    let k = ((p.out_at - a.first) / a.bar.max(1e-3)).round();
    let line = f32::from(u8::from(k.rem_euclid(4.0) == 0.0));
    let clear = f32::from(u8::from(super::craft::clear(a, b, p, ctx.known.lyrics)));
    -0.3 * wait as f32 + 0.8 * line + 1.5 * clear
}

/// A recipe, its bars, the log line on why and the sung lines its swap may cross.
type Picked = (Recipe, (f64, f64), String, u8);

/// The recipe the pair is mixed with: the first by [`super::craft::ranked`] with a plan swapping clear of the
/// singing, else crossing one sung line, else two; None on a skip or a song played whole.
fn pick(a: &Aura, b: &Aura, ctx: &Ctx, seed: u64, pool: &[(Plan, f32)]) -> Option<Picked> {
    if ctx.at.is_some() || whole(a) || whole(b) {
        return None;
    }
    let base = shape(a, b, Kind::LongBlend, &mut seed.clone());
    let (band, from) = super::craft::blend_bars(a, b);
    let least = super::craft::least(a);
    let odds = super::craft::odds(a, b, &base, together(a, b), !unheard(a, b) || near(a, b), ctx.last);
    let sum: f32 = odds.iter().map(|x| x.1).sum();
    let ranked = super::craft::ranked(odds, seed);
    // A cut is the last resort on any pair: any blend or filter crossing a sung line comes first.
    [false, true].into_iter().find_map(|cut| {
        (0..=2u8).find_map(|need| {
            ranked.iter().filter(|x| x.0.kind().0.cut() == cut).find_map(|&(r, w)| {
                let bars = super::craft::bars(r, band, least);
                let ok = |p: &Plan| r.fits(p, bars) && super::craft::mids(a, b, p, ctx.known.lyrics) <= need;
                let line = if need == 0 { String::new() } else { format!(", {need} sung line(s) crossed, none clear") };
                let tag = super::human::tag(super::human::habits(a, b, &base, together(a, b)), r);
                let why = format!("{}{tag}{line}", super::craft::why(a, b, r, w, sum, bars, &from));
                pool.iter().any(|(p, _)| ok(p)).then_some((r, bars, why, need))
            })
        })
    })
}

/// How much a new family must outscore the one a pair was planned with before a replan switches to it: the
/// sampled weights move each replan, and a plan that flips between echo and fade on every look is no plan.
const KEEP_MARGIN: f32 = 0.3;

/// The pair a plan is for, by both songs' lengths and tempos as heard.
fn pair_of(a: &Aura, b: &Aura) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for v in [a.length, a.bpm, b.length, b.bpm] {
        h = (h ^ v.to_bits()).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Puts the best plan of family `kind` first unless the top one beats it clearly.
fn keep_family(scored: &mut [(f32, Plan, Features)], kind: Kind) {
    let Some(i) = scored.iter().position(|s| s.1.kind == kind) else { return };
    let (top, kept) = (scored[0].0, scored[i].0);
    if i > 0 && top - kept <= KEEP_MARGIN.max(0.1 * kept.abs()) {
        scored[..=i].rotate_right(1);
    }
}

/// The tempo gap past which two songs are never beat-mixed (Kim 2020: 94.5% of real stretches under 10%).
pub const BEAT_GAP: f64 = 0.06;

/// Weight of the listener's lean on a shape in such a pair ([`super::taste`]), and the price of failing a clean check.
const SHAPE_SHARE: f32 = 0.5;
const UNCLEAN: f32 = 2.0;

/// How much a late entry into B costs against the scorer's own scale, per [`super::timing::in_cost`].
const TIMING_SHARE: f32 = 1.0;
/// Weight of where real DJs leave A and enter B ([`placed`]).
const PLACE_SHARE: f32 = 1.0;
/// Bars of the phrase lines real cues sit on (84% of real DJ cues), counted from each section's start.
const PHRASE_BARS: f64 = 16.0;

/// How like a real DJ's the plan's places are: A's section and share where it starts leaving, B's where it
/// enters, by the transition prior; labels from Flow's form, else the phrase kinds.
fn placed(a: &Aura, b: &Aura, p: &Plan, ctx: &Ctx) -> f32 {
    let prior = super::transition_prior::prior();
    let label = |s: Option<&super::structure::Structure>, au: &Aura, t: f64| {
        s.and_then(|s| s.at(t)).map(|x| x.label).or_else(|| phrase_label(au, t))
    };
    let frac = |au: &Aura, t: f64| if au.length > 0.0 { t / au.length } else { 0.0 };
    let [sa, sb] = ctx.known.structure;
    prior.place(true, label(sa, a, p.out_at), frac(a, p.out_at))
        + prior.place(false, label(sb, b, p.in_at), frac(b, p.in_at))
}

/// The label of the phrase `t` falls in, from its kind.
fn phrase_label(s: &Aura, t: f64) -> Option<super::structure::Label> {
    use super::structure::Label as L;
    let k = s.phrases.iter().rev().find(|p| p.start <= t + 0.05)?.kind;
    Some(match k {
        PhraseKind::Intro => L::Intro,
        PhraseKind::Build => L::Build,
        PhraseKind::Drop => L::Drop,
        PhraseKind::Breakdown => L::Break,
        PhraseKind::Outro => L::Outro,
        PhraseKind::Chorus => L::Chorus,
        PhraseKind::Verse => L::Verse,
    })
}

/// Lines [`PHRASE_BARS`] apart inside each phrase of `s`, from its start, within `from..to` seconds.
fn phrase_lines(s: &Aura, from: f64, to: f64) -> Vec<f64> {
    let step = PHRASE_BARS * s.bar;
    let mut out = Vec::new();
    if step <= 0.0 {
        return out;
    }
    for p in &s.phrases {
        let end = s.phrase_end(p.start).min(to);
        let mut t = p.start + step;
        while t < end - s.bar * 0.5 {
            if t >= from {
                out.push(t);
            }
            t += step;
        }
    }
    out
}

/// Where real DJs put a mix, as hard limits: B in within the share real entries keep to, A out only once it
/// played long enough and ahead of where it is, on the songs' form ([`lands`]). A skip or tap (`ctx.at`) asks
/// for its own point and keeps only B's limit and what is musical.
fn timed(a: &Aura, b: &Aura, p: &Plan, ctx: &Ctx) -> bool {
    if !super::timing::in_ok(b, p.in_at) || !musical(a, b, p) {
        return false;
    }
    if ctx.at.is_some() {
        return true;
    }
    // A cut leaves A at its end, the window's bars A as it was.
    let gone = if p.kind.cut() { p.out_at + p.bars * a.bar } else { p.out_at };
    let mut earliest = super::timing::earliest_out(a, ctx.known.played, p.bars);
    if p.kind.cut() {
        // Never past A's last section line with room: the share floor past it left the cut no line to land on.
        let soon = ctx.known.played.now + super::timing::LEAD;
        let last = a.phrases.iter().map(|x| x.start).filter(|&t| t >= soon && t <= a.heard_end() + 1e-3);
        earliest = last.reduce(f64::max).map_or(earliest, |t| earliest.min(t));
    }
    gone + 1e-3 >= earliest.max(floor(a, p, ctx)) && (lands(a, b, p) || on_form(b, p, ctx))
}

/// Where A may first be left by plan `p`: real DJs' share floor, or as late as its window still fits.
fn floor(a: &Aura, p: &Plan, ctx: &Ctx) -> f64 {
    let room = (a.heard_end() - p.bars.max(1.0) * a.bar).max(ctx.known.played.now);
    super::timing::floor_out(a, ctx.known.played).min(room)
}

/// Section starts of a song's form, in seconds; empty without one.
fn form_lines(s: Option<&super::structure::Structure>) -> Vec<f64> {
    s.map(|s| s.sections.iter().map(|x| s.seconds(x.from)).collect()).unwrap_or_default()
}

/// A blend or echo that starts on A's section line and enters B on its start, a section line or a 4-bar step.
fn on_form(b: &Aura, p: &Plan, ctx: &Ctx) -> bool {
    let [sa, sb] = ctx.known.structure;
    let near = |l: &[f64], t: f64| l.iter().any(|&x| (x - t).abs() < 0.05);
    !p.kind.cut() && near(&form_lines(sa), p.out_at) && entry_ok(b, p.in_at, sb)
}

/// Whether new analysis broke a plan: it no longer holds where it held, or the pair's beat or form read
/// otherwise; a plan that never held (a fallback) is not made again on the same reading.
pub fn broke(was: (&Aura, &Aura), now: (&Aura, &Aura), p: &Plan) -> bool {
    let read = |(a, b): (&Aura, &Aura)| (together(a, b), unheard(a, b), near(a, b));
    // Lines are compared by where they start: a phrase's energy or kind refined, or float noise, is no new form.
    let lines = |x: &Aura, y: &Aura| {
        x.phrases.len() == y.phrases.len()
            && x.phrases.iter().zip(&y.phrases).all(|(m, n)| (m.start - n.start).abs() < 0.05)
    };
    let same = read(was) == read(now) && lines(was.0, now.0) && lines(was.1, now.1);
    !holds(now.0, now.1, p) && (holds(was.0, was.1, p) || !same)
}

/// What of the songs' reading changed under a plan [`broke`]: named in the log, never the grids both kept.
pub fn what_broke(was: (&Aura, &Aura), now: (&Aura, &Aura)) -> String {
    let read = |(a, b): (&Aura, &Aura)| (together(a, b), unheard(a, b), near(a, b));
    let starts = |x: &Aura| x.phrases.iter().map(|p| p.start).collect::<Vec<_>>();
    let mut said = Vec::new();
    if read(was) != read(now) {
        said.push("whether they share a beat".to_string());
    }
    for (name, x, y) in [("A", was.0, now.0), ("B", was.1, now.1)] {
        if starts(x).len() != starts(y).len() || starts(x).iter().zip(starts(y)).any(|(m, n)| (m - n).abs() >= 0.05) {
            said.push(format!("{name}'s phrases ({} -> {})", x.phrases.len(), y.phrases.len()));
        }
        if (x.heard_end() - y.heard_end()).abs() > 0.5 {
            said.push(format!("{name}'s heard end ({:.0} -> {:.0} s)", x.heard_end(), y.heard_end()));
        }
    }
    if said.is_empty() { "its lyrics or stems".to_string() } else { said.join(", ") }
}

/// Whether a plan made earlier still holds on the songs as heard now (safe, musical, on their form), so new
/// analysis replans only a plan it broke.
pub fn holds(a: &Aura, b: &Aura, p: &Plan) -> bool {
    let ok = safe(a, b, p) && in_time(a, b, p) && super::timing::in_ok(b, p.in_at) && musical(a, b, p);
    let played = super::craft::Recipe::of(p).is_some_and(|r| {
        let (kind, stems) = r.kind();
        stems.is_none_or(|s| !s || (a.stems && b.stems))
            && if kind.cut() {
                !unheard(a, b)
            } else {
                kind == Kind::FilterExit || (together(a, b) && (!unheard(a, b) || near(a, b)))
            }
    });
    let shaped = if whole(a) || whole(b) { plain(a, b, p, false) } else { played };
    // An echo-out between songs that could blend is replanned.
    let blendable = p.kind == Kind::EchoOut && (near(a, b) || (together(a, b) && !unheard(a, b)));
    ok && shaped && !blendable && !super::throws_echo(p) && lands(a, b, p) && super::craft::clear(a, b, p, [None; 2])
}

/// The shapes Flow plays: a long bass-swap blend when both songs are heard on one beat, else A echoed out
/// on its phrase end with B clean on the next downbeat (and on a skip); no stops, scratches or layers.
fn plain(a: &Aura, b: &Aura, p: &Plan, skip: bool) -> bool {
    let blend = together(a, b) && (!unheard(a, b) || near(a, b)) && !skip;
    let end = skip
        || !(whole(a) || whole(b))
        || (p.bars <= super::ECHO_LEAST && (p.out_at - whole_exit(a)).abs() < a.bar * 0.5);
    end && p.kind == if blend { Kind::LongBlend } else { Kind::FilterExit }
}

/// Whether the two can be heard on one beat: tempos within the beat-mix gap and one even meter. Odd meters
/// (9/8 zeibekiko, 7/8 syrtos) are never beatmatched and their BPM is unsure (DATASETS_GREEK.md). The genres'
/// set habit (a cut between waves) is no veto: it echoed out pairs 1% apart on good grids.
pub fn together(a: &Aura, b: &Aura) -> bool {
    // Two sure grids meet up to the ramp's gap: A eased toward B over the window, each bent at most half of it.
    let most = if heard(a) && heard(b) { super::ramp_gap() } else { BEAT_GAP };
    gap(a.bpm, b.bpm).abs() <= most && a.meter == b.meter && !whole(a) && !whole(b)
}

/// Whether the Greek set prior crosses these genres by a blend (trap to drill, not trap to pop); unknown: yes.
fn blended(a: &Aura, b: &Aura) -> bool {
    let (Some(x), Some(y)) = (a.genre.as_deref(), b.genre.as_deref()) else { return true };
    super::greek::prior().technique(x, y).is_none_or(|t| t == "blend")
}

/// A song in an odd meter: played to its end, A's last bar echoed out and B cut in on its downbeat.
fn odd(s: &Aura) -> bool {
    matches!(s.meter, 7 | 9)
}

/// A song played to its end and met by a cut: an odd meter, or a genre the Greek set prior plays whole
/// (kapsoura, entered by a cut or its vocal intro).
fn whole(s: &Aura) -> bool {
    odd(s) || super::greek::prior().whole(s.genre.as_deref())
}

/// Where a song played near whole is left: its last phrase line in its second half with room for a short echo
/// before its outro or heard end, so its tail is not played out; that room's start without lines.
fn whole_exit(a: &Aura) -> f64 {
    let end = a.heard_end();
    let outro = a.phrase(PhraseKind::Outro, true).map(|p| p.start).filter(|&t| t > a.length * 0.5);
    let latest = (outro.unwrap_or(end).min(end) - super::ECHO_LEAST * a.bar).max(0.0);
    let lines = a.phrases.iter().map(|p| p.start).chain(phrase_lines(a, a.length * 0.5, a.length));
    lines.filter(|&t| t <= latest + 1e-3 && t >= a.length * 0.5).reduce(f64::max).unwrap_or(latest)
}

/// What a mix may not do whatever its timing: a long stop, two voices over each other, a cut inside a sung
/// line, or two beats apart in tempo heard together.
fn musical(a: &Aura, b: &Aura, p: &Plan) -> bool {
    // A stop or a cut is short by what it is, whichever move made it.
    if (matches!(p.kind, Kind::Brake | Kind::Spinback) && p.bars > 2.0) || (p.kind.cut() && p.bars > 4.0) {
        return false;
    }
    // Two songs singing over each other unless a lyric move meant it, or a cut in the middle of a sung line.
    let end = p.out_at + p.bars * a.bar;
    if !p.double_vocal && !p.kind.cut() && sung_together(a, b, p) {
        return false;
    }
    if p.kind.cut() && p.ride != Some(VOCAL) && a.vocals(end - a.bar * 0.5, 1.0).0 > 0.5 {
        return false;
    }
    // No flanger over singing: a jet on a voice is the beginner's sound.
    let views = p.layers.iter().flatten().filter_map(|l| compose::view(p, l));
    if std::iter::once(*p).chain(views).any(|v| v.fx.is_some_and(|m| flanged_sung(a, b, &v, &m))) {
        return false;
    }
    // Tempos far apart or meters unlike (a 9/8 zeibekiko and a 4/4 song) drift off each other within a bar
    // when heard together: a cut, or A echoed out with B clean after it, nothing bent.
    if together(a, b) {
        return true;
    }
    (p.kind.cut() || p.kind == Kind::FilterExit || (unheard(a, b) && p.kind == Kind::Fade)) && p.rate == [0.0; 2]
}

/// The stems' places of the voice and the drums.
const VOCAL: u8 = 3;
const DRUMS: u8 = 0;

/// A's stem left over B's last bar before a cut with stems: its voice when it sings into the cut, its drums
/// when that bar of B is near silent; None for the rest.
fn ride(a: &Aura, b: &Aura, p: &Plan) -> Option<u8> {
    if p.kind == Kind::VocalHandoff && p.stems && super::human::acapella_intro(a, b, p) {
        return Some(super::human::VOCAL);
    }
    if p.kind != Kind::DropCut || !p.stems || p.bars < 2.0 {
        return None;
    }
    if a.vocals(p.out_at + (p.bars - 1.0) * a.bar, 1.0).0 > 0.5 {
        return Some(VOCAL);
    }
    let i = ((p.in_at + (p.bars - 1.0) * b.bar - b.first) / b.bar.max(1e-3)).floor();
    (i >= 0.0 && b.bars.get(i as usize).is_some_and(|x| x.energy < 0.2)).then_some(DRUMS)
}

/// A bare blend on a flanging genre's pair gets one beat-synced sweep over A's last 8-32 beats into the drop, at the
/// seam's learned filter chance ([`super::fx_rate`]) scaled by the genre, drawn once per pair, only over unsung bars
/// and if the plan still holds (the linear scorer alone never chose it: 1 of 7 566 candidates).
fn flange(a: &Aura, b: &Aura, best: &mut Plan, fine: &impl Fn(&Plan) -> bool, pair_key: u64, seed: &mut u64) {
    let genre = fx::flanger_genre(a.genre.as_deref().or(b.genre.as_deref()));
    if !best.kind.blend() || best.fx.is_some() || best.layers.iter().any(Option::is_some) || genre <= 0.0 {
        return;
    }
    let r = super::fx_rate::get();
    let chance = r.odds(super::fx_rate::Move::Filter, r.effect(&super::fx_rate::seam(a, b, best))) * f64::from(genre);
    // Its own draw off the pair, apart from the one that set whether the scorer leans to an effect.
    if super::fx_rate::draw(pair_key ^ 0xF1A9_6E25) >= chance {
        return;
    }
    let m = fx::sample_flanger(best.kind, best.bars, seed);
    let q = Plan { fx: Some(m), ..*best };
    let (s, at) = flanged_at(a, b, &q, &m);
    let packed = s
        .bars
        .iter()
        .skip(((at - s.first) / s.bar.max(1e-3)).max(0.0) as usize)
        .take((m.beats / 4.0).max(1.0) as usize);
    if packed.map(|x| x.energy).fold(0.0, f32::max) <= 0.95 && fine(&q) {
        *best = q;
    }
}

/// The song a flanger move plays on and the second it starts there.
fn flanged_at<'s>(a: &'s Aura, b: &'s Aura, p: &Plan, m: &fx::FxMove) -> (&'s Aura, f64) {
    if m.next { (b, p.in_at + m.at * b.bar) } else { (a, p.out_at + m.at * a.bar) }
}

/// Whether a flanger move sweeps over its song's singing.
fn flanged_sung(a: &Aura, b: &Aura, p: &Plan, m: &fx::FxMove) -> bool {
    m.info().name == fx::FLANGER && {
        let (s, at) = flanged_at(a, b, p, m);
        s.vocals(at, (m.beats / 4.0).ceil()).1 > 0
    }
}

/// Whether both voices are heard in one bar of the window; stems hand A's voice to B's on the swap, so a stem plan
/// never sings two at once. Asked of the whole window, a sung outro barred every blend into a song with a verse.
fn sung_together(a: &Aura, b: &Aura, p: &Plan) -> bool {
    let sung = |s: &Aura, at: f64| {
        let i = ((at - s.first) / s.bar.max(1e-3)).floor();
        i >= 0.0 && s.bars.get(i as usize).is_some_and(|x| x.vocal > 0.5)
    };
    !p.stems
        && (0..p.bars.max(1.0) as usize)
            .any(|k| sung(a, p.out_at + k as f64 * a.bar) && sung(b, p.in_at + k as f64 * b.bar))
}

/// Whether a plan sits on the songs' form: a cut ends on A's section end and lands B on its phrase; a blend
/// starts on A's phrase line (an 8-bar line without phrases) over B's phrase or a four-bar step into it.
fn lands(a: &Aura, b: &Aura, p: &Plan) -> bool {
    let (a_ok, b_at) = if p.kind.cut() {
        (super::timing::on_section_end(a, p.out_at + p.bars * a.bar), p.in_at + p.bars * b.bar)
    } else {
        // On an unsure grid past A's last phrase line its 8-bar lines are left, as [`super::timing::next_line`]
        // gives: only an echo or fade is made there, and none landed, so a short song held no plan at all.
        let past = unheard(a, b) && a.phrases.iter().all(|x| x.start < p.out_at - 0.05);
        let every = if a.phrases.is_empty() || past { 8.0 } else { PHRASE_BARS };
        (on_line(a, p.out_at) || step_line(a, p.out_at, every), p.in_at)
    };
    a_ok && entry_ok(b, b_at, None)
}

/// Where B may first be heard: its start, its intro's end, or the line after its first chorus where real DJs'
/// entries say so; never a line inside a phrase (Bonnie into MIAMI entered B at 0:45, mid-song).
fn entry_ok(b: &Aura, at: f64, sb: Option<&super::structure::Structure>) -> bool {
    use super::structure::Label as L;
    let on = |x: f64| (x - at).abs() < 0.05;
    if at <= b.first + 0.05 {
        return true;
    }
    let ph = &b.phrases;
    let intro = ph.iter().find(|x| x.kind != PhraseKind::Intro).map(|x| x.start);
    let hook =
        ph.iter().find(|x| matches!(x.kind, PhraseKind::Chorus | PhraseKind::Drop)).map(|x| b.phrase_end(x.start));
    let mut after = hook.map(|t| (t, phrase_label(b, t)));
    if let Some(s) = sb {
        let secs = &s.sections;
        if secs.first().is_some_and(|x| on(s.seconds(x.from)))
            || secs.iter().find(|x| x.label != L::Intro).is_some_and(|x| on(s.seconds(x.from)))
        {
            return true;
        }
        if let Some(i) = secs.iter().position(|x| matches!(x.label, L::Chorus | L::Drop)) {
            after = secs.get(i + 1).map(|x| (s.seconds(x.from), Some(x.label)));
        }
    }
    if ph.first().is_some_and(|x| on(x.start)) || intro.is_some_and(on) {
        return true;
    }
    let frac = if b.length > 0.0 { at / b.length } else { 0.0 };
    after.is_some_and(|(t, l)| on(t) && super::transition_prior::prior().place(false, l, frac) > 0.0)
}

/// Whether `t` is a whole number of `every` bars on from the start of the phrase it falls in.
fn step_line(s: &Aura, t: f64, every: f64) -> bool {
    let from = s.phrases.iter().map(|p| p.start).filter(|&x| x <= t + 0.05).reduce(f64::max).unwrap_or(s.first);
    let bars = (t - from) / s.bar.max(1e-3);
    (bars - (bars / every).round() * every).abs() < 0.125
}

/// With no candidate left, the plain mix ([`plain`]) from A's next line once it played long enough, B from
/// its start.
fn fallback(a: &Aura, b: &Aura, ctx: &Ctx, seed: &mut u64) -> Plan {
    let blend = together(a, b) && (!unheard(a, b) || near(a, b)) && ctx.at.is_none();
    // Off one beat A is filtered out with B coming up under it: never an echo, and a cut only by a recipe.
    let kind = if blend { Kind::LongBlend } else { Kind::FilterExit };
    let mut p = shape(a, b, kind, seed);
    if unheard(a, b) {
        p.bars = p.bars.min(8.0);
        p.stems = false;
    }
    if let Some(at) = ctx.at {
        // A hand pick: the next bar line, never over the fast mix's bars.
        p.out_at = if a.grid { a.first + ((at - a.first) / a.bar.max(1e-3)).ceil().max(0.0) * a.bar } else { at };
        p.bars = p.bars.min(HAND_MOST);
    } else {
        // A's first section line from there (its phrase lines without a form), the mix shortened to fit
        // before A's heard end rather than moved off the line; the latest line with room if none is late enough.
        let least = match kind {
            Kind::LongBlend => super::timing::blend_least(a.bar),
            Kind::DropCut => 1.0,
            _ => super::ECHO_LEAST,
        };
        let earliest = super::timing::earliest_out(a, ctx.known.played, least);
        let room = (a.heard_end() - least * a.bar).max(0.0);
        let mut form = form_lines(ctx.known.structure[0]);
        if form.is_empty() {
            form = a.phrases.iter().map(|x| x.start).chain(phrase_lines(a, 0.0, a.length)).collect();
        }
        let fits = || form.iter().copied().filter(|&t| t <= room + 1e-3);
        // The first line A's voice is not mid-way through, else the first line.
        let clear_at = |t: f64| super::craft::clear(a, b, &Plan { out_at: t, ..p }, ctx.known.lyrics);
        let line = fits()
            .filter(|&t| t >= earliest && clear_at(t))
            .reduce(f64::min)
            .or_else(|| fits().filter(|&t| t >= earliest).reduce(f64::min))
            .or_else(|| fits().reduce(f64::max));
        p.out_at = line.unwrap_or_else(|| super::timing::next_line(a, earliest).min(room));
        p.bars = p.bars.min(((a.heard_end() - p.out_at) / a.bar.max(1e-3)).floor()).max(least);
        if kind == Kind::DropCut {
            // The cut's bars lead up to the line: A is left on it.
            p.bars = p.bars.min(2.0);
            p.out_at = (p.out_at - p.bars * a.bar).max(0.0);
        }
    }
    if !super::timing::in_ok(b, p.in_at) {
        p.in_at = b.first.min(b.length * super::timing::IN_MOST);
    }
    if kind == Kind::DropCut && b.grid && ctx.at.is_none() {
        // The cut lands on B's first phrase past its intro, its bars before it on B's downbeats: not B's 0:00.
        let lead = p.bars * b.bar;
        let land = b.phrases.iter().filter(|x| x.kind != PhraseKind::Intro).map(|x| x.start);
        let land = land.filter(|&t| t >= b.first + lead - 1e-3 && super::timing::in_ok(b, t - lead)).reduce(f64::min);
        p.in_at = land.unwrap_or(b.first + lead) - lead;
    }
    if ctx.at.is_none() && (whole(a) || whole(b)) {
        let soonest = super::timing::next_line(a, ctx.known.played.now + super::timing::LEAD);
        let out = whole_exit(a).max(soonest.min(a.heard_end() - super::ECHO_LEAST * a.bar));
        (p.bars, p.out_at, p.in_at) = (super::ECHO_LEAST, out.max(0.0), b.first);
    }
    fit(a, b, &mut p);
    // Songs off one beat are never bent: B comes in at its own tempo once A has echoed out.
    if !together(a, b) {
        p.rate = [0.0; 2];
    }
    p
}

/// Hard limits, true safety only: the window inside both songs, tempo within the cap, and resources free (a
/// stem trade needs stems, a roll pattern the rolls left free, layers their slots). The rest is [`soft`].
/// Either song's grid is missing or too unsure to mix on the beat.
fn unheard(a: &Aura, b: &Aura) -> bool {
    !heard(a) || !heard(b)
}

/// Least grid fit to mix on the beat: hip-hop grids the engine fit at 0.56 play in time; a wrong grid fits under 0.5.
pub(super) const HEARD_FIT: f32 = 0.5;

/// A song's beats are heard: a grid sure enough to mix on.
fn heard(a: &Aura) -> bool {
    a.grid && a.confidence >= HEARD_FIT
}

/// Without a grid heard only a short fade, echo-out or cut, so nothing leans on a guessed beat; tempos within
/// [`NEAR_GAP`] still get a short EQ blend, as two songs at one tempo drift too little in 8 bars to clash.
fn in_time(a: &Aura, b: &Aura, p: &Plan) -> bool {
    let short = p.bars <= 8.0;
    !unheard(a, b)
        || (matches!(p.kind, Kind::Fade | Kind::EchoOut | Kind::FilterExit) && short)
        || (p.kind == Kind::DropCut && short && !together(a, b))
        || (near(a, b) && p.kind == Kind::LongBlend && short && !p.stems)
}

/// Tempos this close blend on any grid: the owner disliked echo-outs between songs 1.6% and 2.3% apart.
const NEAR_GAP: f64 = super::human::CLOSE;

/// Whether the two share a tempo closely enough to blend on an unsure grid; a song with no grid never does.
fn near(a: &Aura, b: &Aura) -> bool {
    a.grid && b.grid && gap(a.bpm, b.bpm).abs() <= NEAR_GAP && together(a, b)
}

fn safe(a: &Aura, b: &Aura, p: &Plan) -> bool {
    safe_as(a, b, p, false)
}

/// [`safe`], a hand pick's fast blend let under the least blend (it runs [`HAND_MOST`] bars at most).
fn safe_as(a: &Aura, b: &Aura, p: &Plan, hand: bool) -> bool {
    if p.out_at < 0.0 || p.out_at + p.bars * a.bar > a.length + 1e-6 || p.in_at < 0.0 || p.in_at >= b.length {
        return false;
    }
    // The window runs B's bars, as the mix's start counts it: planned in A's bars alone, a mix into a slower
    // song ran past A's end and was cut a bar at its start.
    if !p.kind.cut() && b.bar > 0.0 && p.out_at + p.bars * super::window_bar(b.bar, p.rate) > a.length + 1e-6 {
        return false;
    }
    // A blend is heard as one: long enough to be a blend, and over A while it is still heard, not its fade-out.
    if p.kind.blend()
        && ((!hand && p.bars < super::timing::blend_least(a.bar) - 1e-6)
            || p.out_at + p.bars * a.bar > a.heard_end() + a.bar)
    {
        return false;
    }
    // Past the cap only a ramped blend of eight bars or more on two sure grids, each song bent the ramp's most.
    let ramped = p.kind.blend() && !unheard(a, b) && p.bars >= 8.0 - 1e-6;
    let cap = if ramped { super::RAMP_CAP + 1e-9 } else { TEMPO_CAP };
    if p.rate.iter().any(|r| r.abs() > cap) {
        return false;
    }
    // With the layers' bends at their height, still within the cap.
    let bent = p.layers.iter().flatten().any(|l| match l.mv {
        Move::Bend { rate, .. } => (p.rate[usize::from(l.side.min(1))] + f64::from(rate)).abs() > TEMPO_CAP,
        _ => false,
    });
    if bent {
        return false;
    }
    let rolls = || p.looped.is_some() || !super::roll_steps(p, 0.0, 0.0).is_empty();
    if p.pattern.is_some_and(|q| {
        (matches!(q.target, Target::Stem(_)) && !p.stems) || (matches!(q.target, Target::Loop { .. }) && rolls())
    }) || p.loop_move.is_some_and(|_| rolls())
    {
        return false;
    }
    if p.layers.iter().flatten().count() > most_layers(p.kind) || hole(a, b, p) {
        return false;
    }
    !p.layers.iter().any(Option::is_some) || compose::fits(p)
}

/// Drops the layers past [`most_layers`] for the plan's kind, the later ones first; true when any went.
pub fn trim_layers(p: &mut Plan) -> bool {
    let most = most_layers(p.kind);
    let mut kept = 0;
    let mut cut = false;
    for l in p.layers.iter_mut().filter(|l| l.is_some()) {
        kept += 1;
        if kept > most {
            *l = None;
            cut = true;
        }
    }
    cut
}

/// How many layers a transition may carry on top of its own moves: a cut is heard as one stroke, so one; the
/// others two. Five stacked on a cut (ladder, bend, gate, backspin, echo) were heard as a mess.
pub fn most_layers(kind: Kind) -> usize {
    if kind.cut() { 1 } else { 2 }
}

/// The deepest dip of the mix below the quieter of A as the window starts and B as it ends, in dB, held
/// longer than a beat; a stop's own silence is let be for one beat.
pub const HOLE_DB: f32 = 6.0;

/// Whether the plan leaves a loudness hole: the two songs' levels through the window, by its fader, EQ,
/// filter, stems and stop, fall more than [`HOLE_DB`] under both songs for over a beat. Songs whose bars
/// are not heard yet are let through.
pub fn hole(a: &Aura, b: &Aura, p: &Plan) -> bool {
    let level = |s: &Aura, secs: f64| -> Option<f32> {
        let i = ((secs - s.first) / s.bar.max(1e-3)).floor();
        (i >= 0.0).then(|| s.bars.get(i as usize).map(|x| x.energy)).flatten()
    };
    let (Some(a0), Some(b1)) = (level(a, p.out_at), level(b, p.in_at + (p.bars - 0.5).max(0.0) * b.bar)) else {
        return false;
    };
    let floor = a0.min(b1);
    if floor < 0.05 {
        return false;
    }
    // A stop layer leaves A silent from the end of its slowing down; the plan's own stop ends with the window.
    let stop = p
        .layers
        .iter()
        .flatten()
        .find(|l| l.side == 0 && matches!(l.mv, Move::Act(_, Act::Brake(_) | Act::Spin(_))))
        .map(|l| l.span().1 / p.meter[0]);
    let step = 1.0 / (4.0 * p.meter[0]);
    let beat = 1.0 / p.meter[0];
    let limit = floor * 10f32.powf(-HOLE_DB / 20.0);
    let gain = |eq: [f32; 3], stems: [f32; 4]| (eq.iter().sum::<f32>() / 3.0) * (stems.iter().sum::<f32>() / 4.0);
    let mut low = 0.0;
    let mut x = 0.0;
    while x < p.bars {
        let m = super::moves(p, x);
        let stopped = stop.is_some_and(|at| x >= at);
        let ea = level(a, p.out_at + x * a.bar).unwrap_or(a0) * if stopped { 0.0 } else { 1.0 };
        let eb = level(b, p.in_at + x * b.bar).unwrap_or(b1);
        // As the mixer plays the fade: its crossfader curve, then the EQ (which holds the equal-power trim).
        let [xa, xb] = super::crossfader(m.fade);
        let ga = gain(m.eq[0], m.stems[0]) * (1.0 - 0.5 * m.filter.abs()) * xa;
        let gb = gain(m.eq[1], m.stems[1]) * xb;
        let heard = ((ea * ga).powi(2) + (eb * gb).powi(2)).sqrt();
        low = if heard < limit { low + step } else { 0.0 };
        if low > beat + 1e-9 {
            return true;
        }
        x += step;
    }
    false
}

/// What used to be ruled out, as learned penalties (starting well against): beat-counted moves without a grid
/// (a matched family, patterns, synced effects, layers), and a cut ending the first song while it sings.
fn soft(a: &Aura, b: &Aura, p: &Plan) -> [f32; SOFT_NF] {
    let grid = a.grid && b.grid;
    let needs = [
        !p.kind.free() && !grid,
        p.pattern.is_some() && !grid,
        p.fx.is_some_and(|m| fx::synced(m.info())) && !a.grid,
        p.loop_move.is_some() && !a.grid,
        p.layers.iter().any(Option::is_some) && !grid,
    ];
    let end = p.out_at + p.bars * a.bar;
    let sung = p.kind.cut() && a.vocals(end - a.bar * 0.5, 1.0).0 > 0.5;
    [needs.iter().filter(|&&n| n).count() as f32, f32::from(u8::from(sung))]
}

/// Every candidate: family x window x mix points x tempo and key route x stems x curve, plus the lyric moves.
fn candidates(a: &Aura, b: &Aura, ctx: &Ctx, seed: &mut u64) -> Vec<(Plan, f32)> {
    let prior = priors::of(a.genre.as_deref()).or_else(|| priors::of(b.genre.as_deref()));
    let median = f64::from(prior.map_or(16.0, |g| g.overlap));
    let downbeat =
        ctx.at.map(|at| if a.grid { a.first + ((at - a.first) / a.bar).ceil().max(0.0) * a.bar } else { at });
    // Mix points on A: phrase lines in its last half, else the end; a skip's next downbeat.
    let mut outs: Vec<Option<f64>> = vec![None];
    // A hand pick may wait up to [`HAND_WAIT`] bars for a line end or a 4-bar line.
    if let Some(d) = downbeat.filter(|_| a.grid) {
        outs.extend((0..=HAND_WAIT as usize).map(|k| d + k as f64 * a.bar).filter(|&t| t < a.length).map(Some));
    }
    let earliest = super::timing::earliest_out(a, ctx.known.played, median.min(8.0));
    if downbeat.is_none() {
        outs.extend(a.phrases.iter().map(|p| p.start).filter(|&s| s >= earliest).map(Some));
        outs.extend(
            a.phrases.iter().map(|p| a.phrase_end(p.start)).filter(|&s| s >= earliest && s < a.length).map(Some),
        );
        outs.extend(phrase_lines(a, earliest, a.length).into_iter().map(Some));
        // Always the next musical line once A has played long enough, so a plan never lands behind it.
        outs.push(Some(super::timing::next_line(a, earliest)));
    }
    // The form's own mix cues, the surest few.
    let cues = |st: Option<&super::structure::Structure>, mix_in: bool| {
        let mut c: Vec<super::structure::Cue> =
            st.map(|s| s.cues.iter().filter(|c| c.mix_in == mix_in).copied().collect()).unwrap_or_default();
        c.sort_by(|x, y| y.score.total_cmp(&x.score));
        c.into_iter().take(3).map(|c| c.at)
    };
    if downbeat.is_none() {
        outs.extend(cues(ctx.known.structure[0], false).filter(|&t| t >= earliest).map(Some));
        outs.extend(form_lines(ctx.known.structure[0]).into_iter().filter(|&t| t >= earliest).map(Some));
    }
    let mut ins = vec![None, Some(b.first)];
    let cap = b.length * super::timing::IN_MOST;
    ins.extend(cues(ctx.known.structure[1], true).filter(|&t| t < cap).map(Some));
    ins.extend(form_lines(ctx.known.structure[1]).into_iter().filter(|&t| t < cap).map(Some));
    // The swap points both forms and lyrics agree on: phrase lines, no line cut, cue table and wordplay.
    let mut swaps = Vec::new();
    if let [Some(sa), Some(sb)] = ctx.known.structure {
        let side = |form, lyrics| super::points::Side { form, lyrics };
        let a_side = side(sa, ctx.known.lyrics[0]);
        swaps = super::points::candidates(a_side, side(sb, ctx.known.lyrics[1]), 4);
        for p in &swaps {
            if downbeat.is_none() && p.out_at >= earliest {
                outs.push(Some(p.out_at));
            }
            if p.in_at < cap {
                ins.push(Some(p.in_at));
            }
        }
    }
    ins.extend(b.phrases.iter().filter(|p| p.kind != PhraseKind::Outro && p.start < cap).map(|p| Some(p.start)));
    ins.extend(phrase_lines(b, 0.0, cap).into_iter().map(Some));
    let mut out = Vec::new();
    for kind in Kind::ALL.into_iter().filter(|&k| k != Kind::EchoOut) {
        // Unheard beats: time-based families, a cut on the 1 between songs apart, a blend when near; no sync.
        let cut = kind == Kind::DropCut && !together(a, b);
        if unheard(a, b)
            && !matches!(kind, Kind::Fade | Kind::FilterExit)
            && !cut
            && !(near(a, b) && kind == Kind::LongBlend)
        {
            continue;
        }
        let base = shape(a, b, kind, seed);
        for &o in &outs {
            let o = o.or(downbeat);
            // Lengths around the genre's median, sampled in octaves, and the family's own.
            let mut lens = vec![base.bars];
            let x = super::technique::input(a, b, &base);
            let learned = super::technique::median_bars(&x, super::technique::class(kind).0);
            let median = learned.unwrap_or(median);
            lens.extend(learned);
            // Each recipe's own bars for the pair (see [`super::craft::bars`]).
            let (band, _) = super::craft::blend_bars(a, b);
            for r in Recipe::ALL.into_iter().filter(|r| r.kind().0 == kind) {
                let (lo, hi) = super::craft::bars(r, band, super::craft::least(a));
                lens.extend([lo, hi]);
            }
            if kind.blend() {
                let mut at = base;
                at.out_at = o.unwrap_or(base.out_at);
                // Its own stream, so the draws after it stay as they were.
                let mut own = *seed ^ 0x5EA4;
                lens.extend(super::imitate::lengths(a, b, &at, 2, &mut own));
            }
            if kind.blend() {
                // Real DJs' blend lengths for the genre or tempo, on 8, 16 or 32 bars.
                let l = super::transition_prior::prior().length_of(a.genre.as_deref().or(b.genre.as_deref()), a.bpm);
                lens.extend([l.p25, l.p50, l.p75].map(super::transition_prior::phrase_bars));
            }
            for _ in 0..2 {
                let z = (next(seed) + next(seed) - 1.0) * 1.5;
                lens.push((median * 2f64.powf(f64::from(z))).round().clamp(1.0, 64.0));
            }
            // The Greek set prior's blend bars for these genres (trap 4-8, club 16-32).
            if let Some((lo, hi)) = super::greek::prior().blend_bars(a.genre.as_deref(), b.genre.as_deref())
                && kind.blend()
            {
                lens.retain(|&l| (lo..=hi).contains(&l));
                lens.push(hi.max(1.0));
            }
            // Genres a set crosses by a cut or an echo blend short when their tempos meet.
            if kind.blend() && !blended(a, b) {
                lens.retain(|&l| l <= 8.0);
                lens.push(8.0);
            }
            if downbeat.is_some() {
                lens.retain(|&l| l <= HAND_MOST);
                lens.extend([1.0, 2.0, HAND_MOST]);
            }
            // A stop or a cut is short by what it is; without a grid heard, a short time-based mix.
            let most = match kind {
                Kind::Brake | Kind::Spinback => 2.0,
                Kind::DropCut | Kind::PowerCut => 4.0,
                _ if unheard(a, b) => 8.0,
                _ => 64.0,
            };
            lens.retain(|&l| l <= most);
            if lens.is_empty() {
                lens.push(base.bars.min(most));
            }
            for &bars in &lens {
                for &i in &ins {
                    for route in 0..4u8 {
                        let mut p = base;
                        p.bars = bars;
                        // A cut ends on the mix point: from a line its window missed every section end.
                        if let Some(o) = o {
                            p.out_at = if kind.cut() && downbeat.is_none() { (o - bars * a.bar).max(0.0) } else { o };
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
                            echo_fx: echo_fx(seed),
                        };
                        fit(a, b, &mut p);
                        p.ride = ride(a, b, &p);
                        out.push((p, 0.0));
                    }
                }
            }
        }
    }
    for l in ctx.lyric {
        out.extend(lyric_plan(a, b, l, seed).map(|p| (p, l.conf)));
    }
    // Real seams nearest the pair warped onto its swap points, and their mutations into each shape.
    if downbeat.is_none() && a.grid && b.grid && !unheard(a, b) {
        let base = shape(a, b, Kind::LongBlend, seed);
        let mut own = *seed ^ 0x5EA3_9A11;
        for (p, _, words) in super::seamplan::plans(a, b, &base, &swaps, &mut own) {
            out.push((p, if words { 0.5 } else { 0.0 }));
        }
    }
    out.extend(hype_moves(a, b, ctx, seed).into_iter().map(|p| (p, 0.0)));
    // A few cuts each tried with a scratch on the way out.
    let cuts: Vec<Plan> = out
        .iter()
        .filter(|(p, _)| matches!(p.kind, Kind::DropCut | Kind::PowerCut | Kind::EchoOut) && p.trigger.is_none())
        .step_by(7)
        .take(6)
        .map(|(p, _)| *p)
        .collect();
    out.extend(scratches(a, ctx, &cuts, seed).into_iter().map(|p| (p, 0.0)));
    with_loops(a, ctx, &mut out);
    // Each family's own plan also tried over a pad part: a riser, a fill or a bridge loop.
    let parts = pad_parts(ctx);
    let firsts: Vec<Plan> =
        Kind::ALL.iter().filter_map(|&k| out.iter().find(|(p, _)| p.kind == k).map(|(p, _)| *p)).collect();
    for &p in &firsts {
        for c in parts.iter().filter(|c| matches!(c.kind, pads::Use::Riser | pads::Use::Fill | pads::Use::BridgeLoop)) {
            out.push((Plan { pad: Some((c.kind, PAD_SEED)), ..p }, 0.0));
        }
    }
    // And with an engine effect, a station scene, a pattern or a loop move, drawn around the priors.
    let stabs = fx::stabs(a.key.map(|k| k.tonic));
    for &p in &firsts {
        for _ in 0..FX_TRIES {
            out.push((Plan { fx: Some(fx::sample_fx(p.kind, p.bars, seed)), ..p }, 0.0));
            out.push((Plan { loop_move: Some(loop_layer(a, b, &p, seed)), ..p }, 0.0));
            let mut q = Plan { pattern: Some(fx::sample_pattern(p.bars, p.stems, &stabs, seed)), ..p };
            if next(seed) < 0.3 {
                q.fx = Some(fx::sample_fx(p.kind, p.bars, seed));
            }
            out.push((q, 0.0));
        }
        out.push((Plan { station: Some(fx::sample_station(p.kind, p.bars, seed)), ..p }, 0.0));
    }
    out
}

/// Effect and pattern moves tried on each family's plan.
const FX_TRIES: usize = 3;

/// A loop move layer for a plan: its tonal sizes tuned to the key it chose, when that song has one.
fn loop_layer(a: &Aura, b: &Aura, p: &Plan, seed: &mut u64) -> fx::LoopMove {
    let keys = [a.key, b.key];
    let mut l = fx::sample_loop(p.kind, p.bars, p.stems, keys.map(|k| k.is_some()), seed);
    if let Some(t) = l.tune.and_then(|s| keys[s]).map(|k| k.tonic) {
        let tune = |v: f64| if fx::rate(v, a.bpm) >= fx::TONAL_HZ { fx::tuned(v, a.bpm, t) } else { v };
        (l.from, l.via, l.to) = (tune(l.from), tune(l.via), tune(l.to));
    }
    l
}

/// A loop move's features: what its sizes sound like, the tone against both keys, what it loops (voice,
/// kick) and where, which stem, how far and which ways it sweeps, and how it lets go.
fn loop_features(a: &Aura, b: &Aura, p: &Plan, l: &fx::LoopMove, x: &mut [f32]) {
    let least = l.least();
    x[0] = 1.0;
    x[1 + fx::LoopKind::of(least, a.bpm).index()] = 1.0;
    x[1 + fx::LoopKind::of(l.from.max(l.to), a.bpm).index()] += 0.5;
    let hz = fx::rate(least, a.bpm);
    if hz >= fx::TONAL_HZ {
        x[7] = ((hz / fx::TONAL_HZ).log2() as f32 / 5.0).min(1.0);
        let off = [a.key, b.key].iter().flatten().map(|k| fx::off_key(hz, k.tonic).abs()).fold(6.0, f64::min);
        x[8] = 1.0 - off as f32 / 3.0;
    }
    let secs = p.out_at + l.at * a.bar;
    x[9] = a.vocals(secs, (l.beats / 4.0).max(1.0)).0;
    let bar = ((secs - a.first) / a.bar).floor().max(0.0) as usize;
    x[10] = a.bars.get(bar).map_or(0.0, |b| b.bass);
    x[11] = if (l.at + l.beats / 4.0 - p.bars).abs() < 0.51 { 1.0 } else { -0.5 };
    x[12] = f32::from(u8::from(l.stem.is_some()));
    x[13] = ((l.from / l.via).log2().abs() + (l.via / l.to).log2().abs()) as f32 / 8.0;
    x[14] = f32::from(u8::from((l.via - l.to).abs() > 1e-9));
    x[15] = f32::from(u8::from(l.release == fx::LoopEnd::Drop));
    x[16] = f32::from(u8::from(l.release == fx::LoopEnd::Grow));
    x[17] = f32::from(u8::from(l.release == fx::LoopEnd::Brake));
    x[18] = f32::from(u8::from(l.stepped));
    x[19] = f32::from(u8::from(l.follow));
}

/// The effect, station and pattern features: family, send, length, rarity, where it sits and the genre's
/// taste for it; a pattern's density, length, hits, target and placing.
fn fx_features(a: &Aura, b: &Aura, p: &Plan, drop_align: bool) -> [f32; FX_NF] {
    let mut x = [0.0; FX_NF];
    let genre = a.genre.as_deref().or(b.genre.as_deref());
    let span = |beats: f64| ((beats / 8.0).max(1e-3).log2() as f32).clamp(-2.0, 2.0);
    let ends = |at: f64, beats: f64| (at + beats / 4.0 - p.bars).abs() < 0.51;
    let fam = |f: Family, x: &mut [f32; FX_NF]| x[1 + f.index()] += 1.0;
    if let Some(m) = p.fx {
        let i = m.info();
        fam(i.family, &mut x);
        x[0] = 1.0;
        x[11] = m.wet.to.max(m.wet.from);
        x[12] = span(m.beats);
        // The next song's accents on its drop, the first's moves on its way out; motion anywhere.
        let fits = if m.next { (m.at - p.bars).abs() < 0.51 && drop_align } else { ends(m.at, m.beats) };
        x[14] = if fits || i.family == Family::Motion { 1.0 } else { -0.5 };
        x[15] = fx::genre_fit(genre, i.family);
        if i.name == fx::FLANGER {
            // A sweep for house, disco and techno builds; a jet over singing or a packed bar only muddies.
            x[15] += fx::flanger_genre(genre);
            let (s, at) = flanged_at(a, b, p, &m);
            let dense = s
                .bars
                .iter()
                .skip(((at - s.first) / s.bar.max(1e-3)).max(0.0) as usize)
                .take((m.beats / 4.0).max(1.0) as usize);
            if dense.map(|x| x.energy).fold(0.0, f32::max) > 0.95 {
                x[14] -= 0.5;
            }
        }
    }
    // How much less likely the seam makes the plan's move (none included) than the global rate; the fixed rarity
    // only while the learned rate is off.
    x[13] = if super::fx_rate::get().ship {
        (-super::fx_rate::prior(a, b, p, 1.0).1).clamp(-2.0, 2.0)
    } else {
        p.fx.map_or(0.0, |m| m.info().rare)
    };
    if let Some(s) = p.station {
        let f = fx::scene_family(s.scene);
        fam(f, &mut x);
        x[11] = x[11].max(s.dial.to);
        x[14] += if ends(s.at, s.beats) { 0.5 } else { -0.25 };
        x[15] += fx::genre_fit(genre, f) * 0.5;
        x[16] = 1.0;
    }
    if let Some(q) = p.pattern {
        let r = q.rhythm;
        x[17] = 1.0;
        x[18] = r.density();
        x[19] = span(r.beats());
        x[20] = r.played() as f32 / 16.0;
        x[21] = f32::from(u8::from(q.target.trades()));
        x[22] = f32::from(u8::from(matches!(q.target, Target::Pad(_) | Target::Cue)));
        if let Target::Pad(stab) = q.target {
            let off = fx::stabs(a.key.map(|k| k.tonic)).into_iter().find(|s| s.0 == stab).and_then(|s| s.1);
            x[46] = stab.fit(genre, off);
        }
        x[23] = f32::from(u8::from(matches!(q.target, Target::Loop { .. })));
        let fits = ends(q.at, r.beats()) && (drop_align || !p.kind.cut());
        x[25] = (if fits { 1.0 } else { -0.5 }) + fx::genre_fit(genre, Family::Stutter) * 0.5;
    }
    x[24] = f32::from(u8::from(p.fx.is_some_and(|m| m.chop.is_some())));
    if let Some(l) = &p.loop_move {
        loop_features(a, b, p, l, &mut x[26..46]);
        x[47] = f32::from(u8::from(l.sample));
    }
    x
}

/// The pad parts' seed and how far they stray: the same parts are made again when the mix starts.
pub const PAD_SEED: u64 = 0x5eed;
pub const PAD_WILD: f32 = 0.25;

fn pad_parts(ctx: &Ctx) -> Vec<pads::Candidate> {
    ctx.known.pads.map(|s| pads::candidates(&s, PAD_SEED, PAD_WILD)).unwrap_or_default()
}

/// A pad part earns its place on a hard pair (tempo or keys apart), as well as it fits; it costs a little.
fn pad_fit(a: &Aura, b: &Aura, p: &Plan, parts: &[pads::Candidate]) -> f32 {
    let Some((u, _)) = p.pad else { return 0.0 };
    let Some(c) = parts.iter().find(|c| c.kind == u) else { return -1.0 };
    let keys = if a.key.is_some() && b.key.is_some() { crate::automix::key_steps(a.key, b.key) / 6.0 } else { 0.3 };
    let hard = (gap(a.bpm, b.bpm).abs() as f32 * 10.0 + keys).min(1.0);
    let suits = match u {
        pads::Use::Riser => p.kind.cut(),
        pads::Use::BridgeLoop => p.kind.free() || p.rate == [0.0; 2],
        _ => !p.kind.free(),
    };
    // A busy or far-strayed part costs more over the song it plays on.
    let f = c.features;
    f.fit * hard * if suits { 1.0 } else { 0.4 } * (1.0 - 0.3 * f.novelty) - 0.1 * f.density.min(1.0) - 0.2
}

/// The share of bars sung between two times.
fn sung(st: &super::structure::Structure, from: f64, to: f64) -> f32 {
    let bar = |t: f64| ((t - st.first) / st.bar.max(1e-3)).max(0.0) as usize;
    let span = st.vocals.sung.get(bar(from)..bar(to).max(bar(from) + 1).min(st.vocals.sung.len()));
    span.map_or(0.0, |s| s.iter().filter(|&&v| v).count() as f32 / s.len().max(1) as f32)
}

/// How well the plan sits on both songs' form: the section left and the one come into, mix cues, and two
/// voices at once.
fn form(a: &Aura, b: &Aura, p: &Plan, ctx: &Ctx) -> f32 {
    use super::structure::Label as L;
    let [Some(sa), Some(sb)] = ctx.known.structure else { return 0.0 };
    let (end, b_end) = (p.out_at + p.bars * a.bar, p.in_at + p.bars * b.bar);
    let la = sa.at(p.out_at + a.bar * 0.5).map(|s| s.label);
    let lb = sb.at(p.in_at + b.bar * 0.5).map(|s| s.label);
    let pair = match (la, lb) {
        (_, Some(L::Outro)) => -1.0,
        (Some(L::Build), Some(L::Drop | L::Chorus)) => 0.9,
        (Some(L::Break), Some(L::Build | L::Drop)) => 0.8,
        (Some(L::Outro | L::Break | L::Bridge), Some(L::Intro | L::Build)) => 1.0,
        (Some(L::Chorus | L::Drop), Some(L::Intro | L::Build | L::Break)) => 0.7,
        (Some(L::Verse | L::PreChorus | L::Build), _) => -0.3,
        _ => 0.0,
    };
    let near = |c: &super::structure::Cue, t: f64, bar: f64| (c.at - t).abs() < bar * 0.5;
    let out_cue = sa.cues.iter().any(|c| !c.mix_in && near(c, p.out_at, a.bar));
    let in_cue = sb.cues.iter().any(|c| c.mix_in && near(c, p.in_at, b.bar));
    let clash = if p.double_vocal { 0.0 } else { sung(sa, p.out_at, end) * sung(sb, p.in_at, b_end) };
    // Where real DJs cue on forms like these (Raveform's aligned mixes), once the tables are on hand.
    let learned = super::cue::lift(sb, p.in_at, b.bpm, true).unwrap_or(0.0)
        + super::cue::lift(sa, p.out_at, a.bpm, false).unwrap_or(0.0);
    pair + 0.3 * f32::from(u8::from(out_cue)) + 0.3 * f32::from(u8::from(in_cue)) - 1.5 * clash + CUE_SHARE * learned
}

/// How much the learned cue tables' lift counts in the form score.
const CUE_SHARE: f32 = 0.3;

/// Loop bridges loop one of A's own loops read from its form (whole or without its voice), inside the window.
fn with_loops(a: &Aura, ctx: &Ctx, out: &mut [(Plan, f32)]) {
    use super::structure::Take;
    let Some(sa) = ctx.known.structure[0] else { return };
    for (p, _) in out.iter_mut().filter(|(p, _)| p.looped.is_some()) {
        let end = p.out_at + p.bars * a.bar;
        let best = sa
            .loops
            .iter()
            .filter(|l| matches!(l.take, Take::Full | Take::Instrumental) && l.bars <= 4)
            .filter(|l| sa.seconds(l.from) >= p.out_at - 8.0 * a.bar && sa.seconds(l.from + l.bars) <= end)
            .max_by(|x, y| x.score.total_cmp(&y.score));
        if let Some(l) = best {
            p.looped = Some((sa.seconds(l.from), sa.seconds(l.from + l.bars)));
        }
    }
}

/// A lyric move as a plan: its window ends where A hands over, B landing on its cue.
fn lyric_plan(a: &Aura, b: &Aura, l: &Action, seed: &mut u64) -> Option<Plan> {
    let kind = match l.kind {
        ActionKind::WordBridge => Kind::RollBuild,
        ActionKind::AnswerCut | ActionKind::RefrainSwap => Kind::DropCut,
        ActionKind::EchoThrow => Kind::EchoOut,
        ActionKind::AcapellaTease | ActionKind::DoubleVocal => Kind::VocalHandoff,
    };
    // A roll wants its word near the beat and long enough to cut; two voices at once, tempos close.
    let off = l.off_beat.unwrap_or(0.0);
    if kind == Kind::RollBuild && (off > 0.25 || l.word_beats.is_some_and(|w| w < 0.25)) {
        return None;
    }
    if l.kind == ActionKind::DoubleVocal && l.tempo_ratio.is_some_and(|r| !(0.94..=1.06).contains(&r)) {
        return None;
    }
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

/// Bend scales' names, starting values and safety caps (tempo fraction, semitones).
const BEND_NAMES: [&str; 2] = ["bend_rate_scale", "bend_shift_scale"];
const BEND_PRIOR: [f32; 2] = [0.02, 1.0];
const BEND_SAFE: [f32; 2] = [compose::BEND_CAP, compose::SHIFT_CAP as f32];

/// How far the program's bends went, the largest of each.
fn bend_used(p: &Plan) -> [f32; 2] {
    p.layers.iter().flatten().fold([0.0f32; 2], |u, l| match l.mv {
        Move::Bend { rate, shift, .. } => [u[0].max(rate.abs()), u[1].max(f32::from(shift.unsigned_abs()))],
        _ => u,
    })
}

/// The prefix of the layer counts' lines in the learned file.
const COUNT: &str = "layers_";

/// Where the hype features start in [`NAMES`].
const HYPE: usize = 31;

/// Hype moves made of the families there are: B's chorus teased over A, A's chorus with its voice out for the room
/// to sing, a pull-up (A spun back off its peak, B from its top), and both songs' drops on one downbeat.
fn hype_moves(a: &Aura, b: &Aura, ctx: &Ctx, seed: &mut u64) -> Vec<Plan> {
    use super::structure::{Label as L, Structure};
    let [Some(sa), Some(sb)] = ctx.known.structure else { return Vec::new() };
    let first = |s: &Structure, l: L, after: f64| {
        s.sections.iter().find(|x| x.label == l && s.seconds(x.from) >= after).map(|x| s.seconds(x.from))
    };
    let mut out = Vec::new();
    if let Some(at) = first(sb, L::Chorus, 0.0) {
        let mut p = shape(a, b, Kind::VocalHandoff, seed);
        p.in_at = at;
        p.stems = a.stems && b.stems;
        fit(a, b, &mut p);
        out.push(p);
    }
    if let Some(at) = first(sa, L::Chorus, a.length * 0.5) {
        for kind in [Kind::DrumBridge, Kind::LoopBridge] {
            let mut p = shape(a, b, kind, seed);
            p.out_at = at;
            p.stems = a.stems;
            fit(a, b, &mut p);
            out.push(p);
        }
    }
    if let Some(peak) = sa.sections.iter().rev().find(|x| matches!(x.label, L::Drop | L::Chorus)) {
        let mut p = shape(a, b, Kind::Spinback, seed);
        p.out_at = (sa.seconds(peak.from + 4.min(peak.to - peak.from)) - p.bars * a.bar).max(0.0);
        p.in_at = b.first;
        fit(a, b, &mut p);
        out.push(p);
    }
    if let (Some(da), Some(db)) = (first(sa, L::Drop, a.length * 0.4), first(sb, L::Drop, 0.0)) {
        let mut p = shape(a, b, Kind::LongBlend, seed);
        let bars = 16.0f64.min(db / b.bar.max(1e-3)).floor();
        if bars >= 4.0 {
            p.bars = bars;
            p.out_at = da - bars * a.bar;
            p.in_at = db - bars * b.bar;
            tempo_and_key(a, b, &mut p, true, true);
            fit(a, b, &mut p);
            out.push(p);
        }
    }
    out
}

/// Which hype move a plan is, read from where it sits on both songs' form, weighed by the songs and the room:
/// a tease by how known B is, a vocal-out by how singable and known A is, a pull-up by the genre's taste for
/// cuts and the room's response, a double drop by the set's tension; and all of them by how recent the last was.
fn hype_of(a: &Aura, b: &Aura, p: &Plan, ctx: &Ctx, cut_prior: f32) -> [f32; 5] {
    use super::audience as au;
    use super::structure::Label as L;
    let [Some(sa), Some(sb)] = ctx.known.structure else { return [0.0; 5] };
    let k = p.kind;
    let (end, b_end) = (p.out_at + p.bars * a.bar, p.in_at + p.bars * b.bar);
    let is = |s: &super::structure::Structure, t: f64, want: &[L]| s.at(t).is_some_and(|x| want.contains(&x.label));
    let tease = k == Kind::VocalHandoff && is(sb, p.in_at + b.bar * 0.5, &[L::Chorus]);
    let vocal_out =
        matches!(k, Kind::DrumBridge | Kind::LoopBridge) && a.stems && is(sa, p.out_at + a.bar * 0.5, &[L::Chorus]);
    let rewind = k == Kind::Spinback && is(sa, end - a.bar * 0.5, &[L::Drop, L::Chorus]) && p.in_at <= b.first + 0.1;
    let double =
        !k.free() && !k.cut() && is(sa, end + a.bar * 0.5, &[L::Drop]) && is(sb, b_end - b.bar * 0.5, &[L::Drop]);
    let [ca, cb] = ctx.known.crowd;
    let room = au::state();
    let f = |on: bool, w: f32| if on { w.max(0.05) } else { 0.0 };
    let any = tease || vocal_out || rewind || double;
    [
        f(tease, cb[au::FAMOUS]),
        f(vocal_out, ca[au::SING] * ca[au::FAMOUS].max(ca[au::OWNER])),
        f(rewind, cut_prior * 3.0 * room[3].max(0.0)),
        f(double, room[1]),
        if any { au::hype_recent() } else { 0.0 },
    ]
}

/// The bar of a song at its `secs`.
fn bar_at(s: &Aura, secs: f64) -> Option<&super::Bar> {
    s.bars.get(((secs - s.first) / s.bar).floor().max(0.0) as usize)
}

fn on_line(s: &Aura, secs: f64) -> bool {
    (secs - s.first).abs() < 0.05
        || s.phrases.iter().any(|p| (p.start - secs).abs() < 0.05 || (s.phrase_end(p.start) - secs).abs() < 0.05)
}

/// What the pair shares, worked out once per choice: how alike their catalogue tags or sound embeddings are (None
/// when neither is known), how close their lyrics' themes, and the set planner's score for the next song.
struct Pair {
    alike: Option<f32>,
    theme: f32,
    pick: f32,
    /// The pad parts the plans may play over.
    parts: Vec<pads::Candidate>,
    /// The room's energy now, 0 to 1, for how busy a program may be.
    room: f32,
}

impl Pair {
    fn of(ctx: &Ctx) -> Self {
        let k = ctx.known;
        let [ta, tb] = k.tags;
        let tags = (!ta.is_empty() && !tb.is_empty()).then(|| {
            let shared: f32 = ta
                .iter()
                .filter_map(|x| {
                    tb.iter().find(|y| y.name.eq_ignore_ascii_case(&x.name)).map(|y| x.confidence.min(y.confidence))
                })
                .sum();
            shared.clamp(0.0, 1.0)
        });
        let sound = match k.embedding {
            // DJ Sugar's own embedding is read as the share of random pairs it beats; the others by their cosine.
            [Some(x), Some(y)] if x.len() == super::embed::DIM && y.len() == x.len() => Some(super::embed::fit(x, y)),
            [Some(x), Some(y)] if x.len() == y.len() => {
                Some(x.iter().zip(y).map(|(p, q)| p * q).sum::<f32>().clamp(0.0, 1.0))
            }
            _ => None,
        };
        let alike = match (tags, sound) {
            (Some(t), Some(s)) => Some(t.max(s)),
            (t, s) => t.or(s),
        };
        let theme = match k.lyrics {
            [Some(x), Some(y)] => {
                let (u, v) = (x.song_emb(), y.song_emb());
                if u.len() == v.len() { u.iter().zip(&v).map(|(p, q)| p * q).sum::<f32>().clamp(0.0, 1.0) } else { 0.0 }
            }
            _ => 0.0,
        };
        Self {
            alike,
            theme,
            pick: k.pick.map_or(0.0, |p| p.tanh().max(0.0)),
            parts: pad_parts(ctx),
            room: super::audience::state()[0],
        }
    }
}

/// The scratches worth a try at the end of a cut: each on where the first song is, its hot cue, and a confirmed
/// sung word (a hook's first), techniques drawn from the engine's list.
fn scratches(a: &Aura, ctx: &Ctx, base: &[Plan], seed: &mut u64) -> Vec<Plan> {
    let mut from = vec![ScratchFrom::Here];
    if let Some((n, _)) = ctx.known.cue {
        from.push(ScratchFrom::HotCue(n));
    }
    let words = ctx.known.lyrics[0].into_iter().flat_map(|i| &i.lines).filter(|l| l.role == super::lyrics::Role::Hook);
    let word = words.flat_map(|l| &l.words).find(|w| w.conf >= 0.5 && (0.15..0.9).contains(&(w.t1 - w.t0)));
    if let Some(w) = word {
        from.push(ScratchFrom::Word(w.t0, w.t1));
    }
    let mut out = Vec::new();
    for p in base {
        for &f in &from {
            let tech = ((next(seed) * techniques::NAMES.len() as f32) as usize).min(techniques::NAMES.len() - 1);
            let Some(g) = techniques::by_name(techniques::NAMES[tech], 0.5, 0.5, 2, 2) else { continue };
            let beats = g.beats();
            if !(0.5..=8.0).contains(&beats) {
                continue;
            }
            let mut q = *p;
            let at = (q.bars - f64::from(beats) / 4.0).max(0.0);
            q.trigger = Some((at, Act::Scratch(Scratch { tech: tech as u8, from: f, beats })));
            // Never over the first song's singing, unless the scratch is of its voice.
            let sung = a.vocals(q.out_at + at * a.bar, f64::from(beats) / 4.0).0 > 0.5;
            if !sung || matches!(f, ScratchFrom::Word(..)) {
                out.push(q);
            }
        }
    }
    out
}

fn features(a: &Aura, b: &Aura, p: &Plan, ctx: &Ctx, pair: &Pair, recent: &[Kind], lyric: f32) -> Features {
    let k = p.kind;
    let matched = !k.free() && !k.cut();
    let g = gap(a.bpm, b.bpm);
    let met = if p.rate == [0.0; 2] { g.abs() } else { 0.0 };
    let steps = |shift: i8| {
        let bk = b.key.map(|k| sugar_analysis::Key {
            tonic: (i16::from(k.tonic) + i16::from(shift)).rem_euclid(12) as u8,
            minor: k.minor,
        });
        if a.key.is_none() || b.key.is_none() { 0.0 } else { crate::automix::key_steps(a.key, bk) / 6.0 }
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
    // How far the echo's ring, tail and delay stray from the priors, on plans that echo.
    let (fx, prior) = (p.curve.echo_fx, super::EchoFx::PRIOR);
    let echoes = matches!(k, Kind::EchoOut | Kind::DropCut | Kind::FilterExit);
    let ring = if k == Kind::EchoOut { fx.freeze - prior.freeze } else { fx.throw[1] - prior.throw[1] };
    let echo = if echoes {
        [
            ring * 5.0,
            ((fx.tail() / prior.tail()).log2() as f32).clamp(-2.0, 2.0),
            (fx.delay / prior.delay).log2() as f32,
        ]
    } else {
        [0.0; 3]
    };
    let hype = hype_of(a, b, p, ctx, cut_prior);
    let base: [f32; BASE] = [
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
        pair.alike.map_or(0.0, |s| {
            s * f32::from(u8::from(matches!(
                k,
                Kind::LongBlend | Kind::VocalHandoff | Kind::LoopBridge | Kind::DrumBridge
            )))
        }),
        pair.alike
            .map_or(0.0, |s| (1.0 - s) * f32::from(u8::from(k.cut() || matches!(k, Kind::FilterExit | Kind::EchoOut)))),
        if matched { pair.pick * (p.bars as f32 / 32.0).min(1.0) } else { 0.0 },
        pair.theme * f32::from(u8::from(k == Kind::VocalHandoff || p.double_vocal)),
        f32::from(u8::from(matches!(p.trigger, Some((_, Act::Scratch(_))))) + scratch_layers(p)) * super::BOLDNESS,
        form(a, b, p, ctx),
        pad_fit(a, b, p, &pair.parts),
        echo[0],
        echo[1],
        echo[2],
        hype[0],
        hype[1],
        hype[2],
        hype[3],
        hype[4],
    ];
    let mut x = [0.0; NF];
    x[..BASE].copy_from_slice(&base);
    // Each layer's effect or pattern counts as the plan's own would, then how they all sit together.
    let mut own = fx_features(a, b, p, drop_align);
    for v in p.layers.iter().flatten().filter_map(|l| compose::view(p, l)) {
        for (o, y) in own.iter_mut().zip(fx_features(a, b, &v, drop_align)) {
            *o += y;
        }
    }
    x[BASE..BASE + FX_NF].copy_from_slice(&own);
    x[BASE + FX_NF..BASE + FX_NF + IX_NF].copy_from_slice(&compose::interaction(a, b, p, pair.room));
    x[NF - SOFT_NF..].copy_from_slice(&soft(a, b, p));
    x
}

fn scratch_layers(p: &Plan) -> u8 {
    p.layers.iter().flatten().filter(|l| matches!(l.mv, Move::Act(_, Act::Scratch(_)))).count() as u8
}

/// Composes the best few plans into layered programs (beam, mutations, crossover; [`compose::search`]) and
/// puts what scores better among the candidates. The scored plans' network share rides along as an offset.
fn compose_top(
    br: &Brain,
    (a, b, ctx): (&Aura, &Aura, &Ctx),
    (pair, w): (&Pair, &Features),
    scored: &mut Vec<(f32, Plan, Features)>,
    seed: &mut u64,
) {
    // The stacking, grid and tempo prior is a real prior: on every candidate, not a feature to outweigh.
    for (s, p, _) in scored.iter_mut() {
        *s -= compose::prior(a, b, p);
    }
    scored.sort_by(|x, y| y.0.total_cmp(&x.0));
    let linear = |p: &Plan| -> f32 {
        let x = features(a, b, p, ctx, pair, &br.recent, 0.0);
        w.iter().zip(&x).map(|(w, v)| w * v).sum::<f32>() - compose::prior(a, b, p)
    };
    // Distinct families first, so the programs differ in their base mix too.
    let mut beams: Vec<(f32, Plan)> = Vec::new();
    for (s, p, _) in scored.iter() {
        if beams.len() < 4 && !beams.iter().any(|(_, q)| q.kind == p.kind) {
            beams.push((s - linear(p), *p));
        }
    }
    let menu = Menu::of((a, b), ctx, pair, (false, br.bend));
    let found = compose::search(&beams, &br.counts, |p, s| propose(&menu, p, s), linear, Budget::adaptive(), seed);
    for (s, mut p) in found.into_iter().filter(|(_, p)| p.layers.iter().any(Option::is_some)).take(8) {
        // Past the cap the last-drawn layers go, priced again without them.
        let s = if trim_layers(&mut p) { linear(&p) } else { s };
        // Beat-timed layers on a grid never heard are out, not just priced.
        let unheard = unheard(a, b) && compose::beat_layers(&p) > 0;
        if safe(a, b, &p) && in_time(a, b, &p) && !unheard {
            scored.push((s, p, features(a, b, &p, ctx, pair, &br.recent, 0.0)));
        }
    }
    scored.sort_by(|x, y| y.0.total_cmp(&x.0));
}

/// What layers can be drawn from: the first song, its lyric moves, the pad parts, whether kept samples exist,
/// and for a remix only moves on the playing deck.
struct Menu<'a> {
    a: &'a Aura,
    b: &'a Aura,
    lyric: &'a [Action],
    parts: &'a [pads::Candidate],
    samples: bool,
    remix: bool,
    /// The bend scales learned, and the playing song's confirmed words (start, end, of a hook).
    bend: [f32; 2],
    words: Vec<(f64, f64, bool)>,
}

impl<'a> Menu<'a> {
    fn of((a, b): (&'a Aura, &'a Aura), ctx: &'a Ctx, pair: &'a Pair, (remix, bend): (bool, [f32; 2])) -> Self {
        let samples = super::capture::kept().lock().is_ok_and(|k| !k.bank.items.is_empty());
        let lines = ctx.known.lyrics[0].into_iter().flat_map(|i| &i.lines);
        let words = lines
            .flat_map(|l| l.words.iter().map(move |w| (w, l.role == super::lyrics::Role::Hook)))
            .filter(|(w, _)| w.conf >= 0.5 && w.t1 > w.t0)
            .map(|(w, hook)| (w.t0, w.t1, hook))
            .collect();
        Self { a, b, lyric: ctx.lyric, parts: &pair.parts, samples, remix, bend, words }
    }
}

/// A bar of the window drawn on its grid.
fn bar_in(p: &Plan, seed: &mut u64) -> f64 {
    (f64::from(next(seed)) * p.bars).floor()
}

/// A layer drawn around the program's priors: an effect, pattern, scratch, station scene, pad part, sample, loop
/// size change, tempo or key bend, brake/spinback or live hand, picked by the move prior's rates lifted by the
/// moves already in the program; moves without a rate share its innovation.
fn propose(m: &Menu, p: &Plan, seed: &mut u64) -> Option<Layer> {
    #[derive(Clone, Copy)]
    enum Pick {
        Fx,
        Pattern,
        Scratch,
        Station,
        Pad,
        Sample,
        Loop,
        Bend,
        Stop,
        Live,
    }
    let a = m.a;
    let prior = super::move_prior::get();
    let live = compose::live_types(p.stems);
    let mut options: Vec<(Pick, &[&str])> = vec![
        (Pick::Fx, &["reverb", "echo", "filter"][..]),
        (Pick::Pattern, &["eq"][..]),
        (Pick::Scratch, &[][..]),
        (Pick::Station, &[][..]),
        (Pick::Pad, &[][..]),
        (Pick::Loop, &["loop"][..]),
        (Pick::Live, live.as_slice()),
    ];
    if m.samples {
        options.push((Pick::Sample, &[][..]));
    }
    if !m.remix {
        options.push((Pick::Bend, &["rate"][..]));
        options.push((Pick::Stop, &[][..]));
    }
    let moving: Vec<&str> = p.layers.iter().flatten().filter_map(compose::move_type).collect();
    let types: Vec<&[&str]> = options.iter().map(|o| o.1).collect();
    let pick = options[prior.pick(&types, &moving, next(seed))].0;
    // Effects and loops as often as DJs reach for them on a seam like this, not at one rate for every pair.
    if matches!(pick, Pick::Fx | Pick::Loop) && f64::from(next(seed)) > super::fx_rate::lift(a, m.b, p) {
        return None;
    }
    let side = if m.remix { 0 } else { u8::from(next(seed) < 0.3) };
    let layer = |side: u8, mv: Move| Some(Layer { side, mv, words: false });
    match pick {
        Pick::Fx => {
            if next(seed) < prior.vocal_tail as f32
                && let Some(l) = lyric_layer(m, p, seed)
            {
                return Some(l);
            }
            let mut f = fx::sample_fx_like(p.kind, p.bars, &moving, seed);
            if f.info().family == Family::Delay {
                return None;
            }
            f.next &= !m.remix;
            layer(u8::from(f.next), Move::Fx(f))
        }
        Pick::Pattern => {
            let q = fx::sample_pattern(p.bars, p.stems, &fx::stabs(a.key.map(|k| k.tonic)), seed);
            (!(m.remix && q.target.trades())).then_some(Layer { side, mv: Move::Pattern(q), words: false })
        }
        Pick::Scratch => {
            let tech = ((next(seed) * techniques::NAMES.len() as f32) as usize).min(techniques::NAMES.len() - 1);
            let beats = techniques::by_name(techniques::NAMES[tech], 0.5, 0.5, 2, 2)?.beats();
            if !(0.5..=8.0).contains(&beats) {
                return None;
            }
            let at = bar_in(p, seed);
            // Never over the first song's singing.
            if side == 0 && a.vocals(p.out_at + at * a.bar, f64::from(beats) / 4.0).0 > 0.5 {
                return None;
            }
            layer(side, Move::Act(at, Act::Scratch(Scratch { tech: tech as u8, from: ScratchFrom::Here, beats })))
        }
        Pick::Station => layer(0, Move::Station(fx::sample_station(p.kind, p.bars, seed))),
        Pick::Pad => {
            let c = m.parts.get(((next(seed) * m.parts.len() as f32) as usize).min(m.parts.len().max(1) - 1))?;
            let at = bar_in(p, seed);
            let bars = (c.bars as f64).min(p.bars - at).max(1.0);
            layer(0, Move::Pad { at, bars, part: c.kind, seed: u64::from(next(seed).to_bits()) })
        }
        Pick::Sample => {
            let uses = super::capture::Use::ALL;
            let how = uses[((next(seed) * uses.len() as f32) as usize).min(uses.len() - 1)];
            let at = bar_in(p, seed);
            let bars = [1.0_f64, 2.0, 4.0][((next(seed) * 3.0) as usize).min(2)].min(p.bars - at).max(1.0);
            layer(side, Move::Sample { at, bars, how })
        }
        Pick::Loop => {
            let l = fx::LoopMove { next: side == 1, ..loop_layer(a, m.b, p, seed) };
            layer(side, Move::Loop(l))
        }
        Pick::Bend => {
            let at = bar_in(p, seed);
            let bars = (2.0 + (next(seed) * 6.0).floor() as f64).min(p.bars - at).max(1.0);
            // Near normal around the learned scales, cut at the safety caps.
            let z = |seed: &mut u64| (0..4).map(|_| next(seed)).sum::<f32>() - 2.0;
            let rate = (z(seed) * m.bend[0]).clamp(-compose::BEND_CAP, compose::BEND_CAP);
            let cap = f32::from(compose::SHIFT_CAP);
            let shift = if side == 1 { (z(seed) * m.bend[1]).round().clamp(-cap, cap) as i8 } else { 0 };
            layer(side, Move::Bend { at, bars, rate, shift })
        }
        Pick::Stop => {
            let secs = 0.5 + next(seed) * 1.5;
            let act = if next(seed) < 0.5 { Act::Brake(secs) } else { Act::Spin(secs) };
            layer(0, Move::Act((p.bars - 1.0).max(0.0), act))
        }
        Pick::Live => Some(compose::sample_live(p, side, &moving, seed)),
    }
}

/// A move on a lyric action's word inside the window: an echo thrown on it, a scratch of it, the next song's
/// voice teased in over it on the stems, or the fader cut on its answer.
fn lyric_layer(m: &Menu, p: &Plan, seed: &mut u64) -> Option<Layer> {
    let a = m.a;
    let inside: Vec<&Action> =
        m.lyric.iter().filter(|l| l.a_from >= p.out_at && l.a_from < p.out_at + p.bars * a.bar).collect();
    let Some(l) = inside.get(((next(seed) * inside.len() as f32) as usize).min(inside.len().max(1) - 1)) else {
        return if m.remix { own_words(m, p, seed) } else { None };
    };
    let at = ((l.a_from - p.out_at) / a.bar).floor();
    let words = |side: u8, mv: Move| Some(Layer { side, mv, words: true });
    match l.kind {
        ActionKind::EchoThrow => {
            let f = (0..8).map(|_| fx::sample_fx(p.kind, p.bars, seed)).find(|f| f.info().family == Family::Delay)?;
            words(0, Move::Fx(fx::FxMove { at, beats: 4.0, next: false, ..f }))
        }
        ActionKind::WordBridge => {
            let tech = ((next(seed) * techniques::NAMES.len() as f32) as usize).min(techniques::NAMES.len() - 1);
            let beats = techniques::by_name(techniques::NAMES[tech], 0.5, 0.5, 2, 2)?.beats().clamp(0.5, 4.0);
            let from = ScratchFrom::Word(l.a_from, l.a_from + l.word_beats.unwrap_or(1.0) * a.bar / 4.0);
            words(0, Move::Act(at, Act::Scratch(Scratch { tech: tech as u8, from, beats })))
        }
        _ if m.remix => own_words(m, p, seed),
        ActionKind::AcapellaTease | ActionKind::DoubleVocal if p.stems => {
            let q = fx::sample_pattern(p.bars, true, &[], seed);
            words(1, Move::Pattern(fx::Pattern { target: Target::Stem(3), at, ..q }))
        }
        _ => {
            let q = fx::sample_pattern(p.bars, false, &[], seed);
            words(0, Move::Pattern(fx::Pattern { target: Target::Fader, at, ..q }))
        }
    }
}

/// A move on the playing song's own words inside the window: an echo thrown on a word, or a hook's word looped
/// (its voice alone where there are stems).
fn own_words(m: &Menu, p: &Plan, seed: &mut u64) -> Option<Layer> {
    let a = m.a;
    let end = p.out_at + p.bars * a.bar;
    let inside: Vec<_> = m.words.iter().filter(|w| w.0 >= p.out_at && w.1 < end).collect();
    let &&(t0, t1, hook) = inside.get(((next(seed) * inside.len() as f32) as usize).min(inside.len().max(1) - 1))?;
    let at = ((t0 - p.out_at) / a.bar).floor();
    let words = |mv: Move| Some(Layer { side: 0, mv, words: true });
    if hook && next(seed) < 0.6 {
        // The loop's size: the word's length in beats, to a power of two.
        let beats = ((t1 - t0) / a.bar * 4.0).max(0.125);
        let size = 2f64.powf(beats.log2().round()).clamp(0.125, 4.0);
        let l = loop_layer(a, a, p, seed);
        let stem = if p.stems { Some(3) } else { l.stem };
        let mv =
            fx::LoopMove { next: false, at, beats: 4.0, from: size, via: size, to: size, stem, sample: false, ..l };
        return words(Move::Loop(mv));
    }
    let f = (0..8).map(|_| fx::sample_fx(p.kind, p.bars, seed)).find(|f| f.info().family == Family::Delay)?;
    words(Move::Fx(fx::FxMove { at, beats: 4.0, next: false, ..f }))
}

/// A short program over the song alone from `at` (a downbeat): layers only, scored as a transition's; None
/// when nothing beats playing on. `want` limits its layers to one kind, `bars` sets its length (to a drop),
/// `most` how many layers it may stack (a combo's).
pub fn remix(
    a: &Aura,
    at: f64,
    known: &Known,
    seed: u64,
    want: Option<fn(&compose::Layer) -> bool>,
    bars: Option<f64>,
    most: Option<usize>,
) -> Option<Plan> {
    let mut seed = seed;
    let ctx = Ctx { last: None, at: None, lyric: &[], known };
    let pair = Pair::of(&ctx);
    let br = brain().lock().ok()?;
    let w = br.sample(&mut seed);
    let mut base = shape(a, a, Kind::LongBlend, &mut seed);
    let drawn = super::remix::bars(&mut seed);
    let bars = bars.unwrap_or(drawn);
    base = Plan {
        out_at: at,
        in_at: at,
        bars,
        swap: bars,
        rate: [0.0; 2],
        shift: 0,
        looped: None,
        double_vocal: false,
        stems: a.stems,
        trigger: None,
        pad: None,
        fx: None,
        station: None,
        pattern: None,
        loop_move: None,
        layers: [None; compose::MAX_EXTRA],
        id: 0,
        meter: [f64::from(a.meter.max(1)); 2],
        ..base
    };
    if at + bars * a.bar > a.length {
        return None;
    }
    // Only the layers' own features and how they sit together: the base mix is not played.
    let score = |p: &Plan| -> f32 {
        let mut own = [0.0; FX_NF];
        for v in p.layers.iter().flatten().filter_map(|l| compose::view(p, l)) {
            for (o, y) in own.iter_mut().zip(fx_features(a, a, &v, false)) {
                *o += y;
            }
        }
        let ix = compose::interaction(a, a, p, pair.room);
        let fx: f32 = w[BASE..BASE + FX_NF].iter().zip(&own).map(|(w, v)| w * v).sum();
        fx + w[BASE + FX_NF..BASE + FX_NF + IX_NF].iter().zip(&ix).map(|(w, v)| w * v).sum::<f32>()
    };
    let menu = Menu::of((a, a), &ctx, &pair, (true, br.bend));
    // A move of one family proposes only layers of it: drawn from the whole menu and kept only when every layer
    // was of the family, a ride or an accent was nearly never found and every one of them went unplayed.
    let draws = if want.is_some() { WANT_DRAWS } else { 1 };
    let kind_of =
        |p: &Plan, s: &mut u64| (0..draws).find_map(|_| propose(&menu, p, s).filter(|l| want.is_none_or(|w| w(l))));
    let found = compose::search(&[(0.0, base)], &br.counts, kind_of, score, Budget::adaptive(), &mut seed);
    let base_score = score(&base);
    let most = most.unwrap_or_else(|| super::remix::most_layers(a.genre.as_deref()));
    let ok = |p: &Plan| {
        let n = p.layers.iter().flatten().count();
        let kind = want.is_none_or(|w| p.layers.iter().flatten().all(w));
        n > 0 && n <= most && kind && compose::fits(p)
    };
    // A move already drawn by its own learned chance plays its best program; a free moment must beat playing on.
    let found: Vec<_> = found.into_iter().filter(|(_, p)| ok(p)).collect();
    let best = found.iter().copied().max_by(|x, y| x.0.total_cmp(&y.0));
    if want.is_some() {
        return best.map(|(_, p)| p);
    }
    best.filter(|(s, _)| *s > base_score).map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 124 BPM house song, its bars at `vocal`, on 16-bar phrases: intro, drop, breakdown, build, drop, outro.
    fn house(vocal: f32) -> Aura {
        use super::super::{Bar, Phrase, PhraseKind};
        let bar = 240.0 / 124.0;
        let n = 128;
        let mk = |b: usize, kind| Phrase { start: b as f64 * bar, kind, energy: 0 };
        Aura {
            bpm: 124.0,
            grid: true,
            confidence: 0.9,
            bar,
            length: n as f64 * bar,
            bars: (0..n)
                .map(|i| Bar { energy: if (48..64).contains(&i) { 0.5 } else { 0.8 }, bass: 0.4, bright: 0.3, vocal })
                .collect(),
            phrases: vec![
                mk(0, PhraseKind::Intro),
                mk(16, PhraseKind::Drop),
                mk(48, PhraseKind::Breakdown),
                mk(64, PhraseKind::Build),
                mk(80, PhraseKind::Drop),
                mk(112, PhraseKind::Outro),
            ],
            genre: Some("house".into()),
            ..super::super::timing::tests::bare(0.0)
        }
    }

    fn flanger(p: &Plan) -> Option<fx::FxMove> {
        p.fx.filter(|m| m.info().name == fx::FLANGER)
    }

    /// Over many seeds a house pair gets the flanger now and then (a build sweep of 8-32 beats on A up to the
    /// drop), never every mix, never on singing, and never with an echo.
    #[test]
    fn house_builds_get_a_flanger_sometimes_and_sung_ones_never() {
        let known = Known::default();
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        let (a, b) = (house(0.0), house(0.0));
        let seeds = 1..=SEEDS;
        let mut hits = 0;
        for s in seeds.clone() {
            let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
            if let Some(m) = flanger(&p) {
                hits += 1;
                assert!(!m.next && [8.0, 16.0, 32.0].contains(&m.beats), "{m:?}");
                assert!((m.at * 4.0 + m.beats - p.bars * 4.0).abs() < 1e-6, "ends on the drop: {m:?} in {}", p.bars);
                assert!(!crate::flow::throws_echo(&p) && !p.fx.is_some_and(|f| f.info().family == Family::Delay));
            }
        }
        let rate = hits as f32 / SEEDS as f32;
        eprintln!("flanger on {hits} of {SEEDS} house mixes");
        assert!((0.02..=0.4).contains(&rate), "flanger on {hits} of {SEEDS} house mixes");
        let (a, b) = (house(1.0), house(1.0));
        for s in seeds {
            let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
            assert!(flanger(&p).is_none(), "a flanger over singing: {p:?}");
        }
    }

    const SEEDS: u64 = 60;

    #[test]
    fn a_flanger_over_a_sung_bar_is_not_musical() {
        let (a, b) = (house(0.0), house(0.0));
        let mut seed = 3;
        let mut p = super::super::shape(&a, &b, Kind::LongBlend, &mut seed);
        p.out_at = 64.0 * a.bar;
        let m =
            (0..400).map(|_| fx::sample_fx(p.kind, p.bars, &mut seed)).find(|m| m.info().name == fx::FLANGER).unwrap();
        p.fx = Some(m);
        let mut sung = a.clone();
        let from = ((p.out_at - a.first) / a.bar) as usize + m.at as usize;
        sung.bars[from].vocal = 1.0;
        assert!(!flanged_sung(&a, &b, &p, &m) && flanged_sung(&sung, &b, &p, &m));
        assert!(!musical(&sung, &b, &p));
        assert!(
            fx_features(&a, &b, &p, true)[15]
                > fx_features(&Aura { genre: Some("pop".into()), ..a.clone() }, &b, &p, true)[15]
        );
    }

    fn layer(side: u8, mv: Move) -> Option<Layer> {
        Some(Layer { side, mv, words: false })
    }

    /// The Kiamos into Parallili drop cut carried a ladder, a bend, a gate, a backspin and an echo.
    #[test]
    fn a_cut_carries_one_layer_and_the_others_two() {
        use super::super::timing::tests::bare;
        let a = bare(200.0);
        let mut p = super::super::shape(&a, &a, Kind::DropCut, &mut 5);
        let bend = Move::Bend { at: 0.0, bars: 1.0, rate: 0.01, shift: 0 };
        for (k, l) in p.layers.iter_mut().enumerate() {
            *l = layer(0, bend);
            if k == 4 {
                break;
            }
        }
        assert!(p.layers.iter().flatten().count() >= 2);
        assert!(!safe(&a, &a, &p), "a stacked cut is never played");
        assert!(trim_layers(&mut p));
        assert_eq!(p.layers.iter().flatten().count(), 1);
        let mut q = super::super::shape(&a, &a, Kind::LongBlend, &mut 5);
        q.layers.iter_mut().take(4).for_each(|l| *l = layer(0, bend));
        trim_layers(&mut q);
        assert_eq!(q.layers.iter().flatten().count(), most_layers(Kind::LongBlend).min(q.layers.len()));
        assert_eq!((most_layers(Kind::DropCut), most_layers(Kind::LongBlend)), (1, 2));
    }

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

    /// The log's Armenian song in an odd meter: it was echoed out over 1 bar at 2:50 of 2:55, after no candidate
    /// held. It leaves on its last phrase line before its outro, over a short echo.
    #[test]
    fn a_song_played_whole_leaves_on_a_line_before_its_outro() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let bar = 7.0 * 60.0 / 171.0;
        let mk = |k: usize, kind| Phrase { start: k as f64 * bar, kind, energy: 0 };
        let phrases = vec![
            mk(0, PhraseKind::Intro),
            mk(8, PhraseKind::Verse),
            mk(24, PhraseKind::Chorus),
            mk(40, PhraseKind::Verse),
            mk(52, PhraseKind::Chorus),
            mk(64, PhraseKind::Outro),
        ];
        let a = Aura { bpm: 171.0, grid: true, confidence: 0.03, bar, meter: 7, phrases, ..bare(175.0) };
        let b = Aura { bpm: 172.8, grid: true, confidence: 0.17, bar: 240.0 / 172.8, ..bare(208.0) };
        let known = Known::default();
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        for s in 1..6 {
            let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
            assert_eq!(p.kind, Kind::FilterExit, "{p:?}");
            assert!((p.bars - crate::flow::ECHO_LEAST).abs() < 1e-6, "{p:?}");
            assert!((p.out_at - 52.0 * bar).abs() < 1e-3, "on the last chorus, before the outro: {p:?}");
            assert!(p.out_at + p.bars * a.bar <= 64.0 * bar + 1e-3, "{p:?}");
        }
    }

    /// The pairs of `flow_log_0426`, profiles empty: B never enters late, A plays long enough, plans land ahead.
    #[test]
    fn the_logs_pairs_play_long_enough_and_enter_early() {
        use super::super::timing::{IN_MOST, LEAD, Played, tests::bare};
        let (a, b) = (bare(269.0), bare(238.0));
        for (entered, now) in [(0.0, 18.0), (174.0, 207.0), (71.0, 82.0), (44.0, 60.0)] {
            let known = Known { played: Played { entered, now, setting: 2, hook: 0.0 }, ..Known::default() };
            let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
            let p = choose_with(&mut Brain::default(), &a, &b, &ctx, 7);
            let least = entered + 0.65 * (a.length - entered);
            assert!(p.out_at >= now + LEAD - 1e-6 && p.out_at >= least - 1e-6, "{entered} {now}: out {}", p.out_at);
            assert!(p.in_at <= b.length * IN_MOST, "in {}", p.in_at);
            assert!(p.out_at + p.bars * a.bar <= a.length + 1e-6);
            // No form heard: a cut would land on a guessed bar, so only the song's own end takes one.
            assert!(!p.kind.cut() || (p.out_at + p.bars * a.bar - a.length).abs() < 1.0, "{:?}", p.kind);
        }
    }

    /// Tempos 27% apart, or a 9/8 song against a 4/4 one: never heard together, A filtered out or cut.
    #[test]
    fn far_tempos_and_unlike_meters_are_never_beat_mixed() {
        use super::super::timing::tests::bare;
        let heard =
            |bpm: f64, meter: u8| Aura { bpm, grid: true, confidence: 0.9, bar: 240.0 / bpm, meter, ..bare(240.0) };
        let pairs = [
            (heard(100.0, 4), heard(127.0, 4)),
            (heard(120.0, 9), heard(121.0, 4)),
            (heard(120.0, 7), heard(120.0, 7)),
        ];
        for (a, b) in pairs {
            for s in 1..8 {
                let known = Known::default();
                let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
                let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
                let apart = matches!(p.kind, Kind::FilterExit | Kind::DropCut | Kind::RollBuild);
                assert!(apart && p.rate == [0.0; 2], "{p:?}");
                if odd(&a) {
                    assert!(
                        p.bars <= crate::flow::ECHO_LEAST && (p.out_at - whole_exit(&a)).abs() < a.bar * 0.5,
                        "{p:?}"
                    );
                }
            }
        }
    }

    /// Songs 16% apart with a form: a cut's window ends on A's line, so a recipe holds and nothing falls back.
    #[test]
    fn apart_songs_with_a_form_get_a_recipe() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        // Sung but for the last two bars of each eight, as a verse breathes before its line.
        let song = |bpm: f64, sung: bool| {
            let bar = 240.0 / bpm;
            let kind = |k: usize| if k == 0 { PhraseKind::Intro } else { PhraseKind::Drop };
            let phrases = (0..7).map(|k| Phrase { start: (k * 16) as f64 * bar, kind: kind(k), energy: 0 }).collect();
            let vocal = |i: usize| if sung && i % 8 < 6 { 0.9 } else { 0.0 };
            let bars = (0..112).map(|i| super::super::Bar { energy: 0.6, bass: 0.5, bright: 0.5, vocal: vocal(i) });
            let bars = bars.collect();
            Aura { bpm, grid: true, confidence: 0.9, bar, phrases, bars, ..bare(112.0 * bar) }
        };
        for (a, b) in [(song(120.0, false), song(140.0, false)), (song(120.0, true), song(140.0, true))] {
            let known = Known::default();
            let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
            for s in 1..6 {
                let pool: Vec<(Plan, f32)> = candidates(&a, &b, &ctx, &mut s.clone())
                    .into_iter()
                    .filter(|(p, _)| safe(&a, &b, p) && in_time(&a, &b, p) && timed(&a, &b, p, &ctx))
                    .collect();
                assert!(pick(&a, &b, &ctx, s, &pool).is_some(), "no recipe held of {}", pool.len());
                let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
                // 16.7% apart on sure grids: a ramped blend or A filtered out, eight bars at least. Two songs
                // singing over every bar hold no blend or filter, so a cut is their last resort.
                let sung = a.bars[0].vocal > 0.5;
                assert!(
                    ((p.kind.blend() || p.kind == Kind::FilterExit) && p.bars >= 8.0) || (sung && p.kind.cut()),
                    "{p:?}"
                );
                assert!(p.rate.iter().all(|r| r.abs() <= crate::flow::RAMP_CAP + 1e-9), "{p:?}");
            }
        }
    }

    /// The log's MIAMI (86 by its catalogue, a 0.42 grid, rapped) into Aftoktonia (97.1, an unread grid), 12.8%
    /// apart with stems made: A filtered out, or a cut on A's phrase end as the last resort; never the fallback.
    #[test]
    fn far_tempo_pair_with_stems_gets_a_recipe() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let song = |bpm: f64, confidence: f32, length: f64| {
            let bar = 240.0 / bpm;
            let n = (length / bar) as usize;
            let kind = |k: usize| if k == 0 { PhraseKind::Intro } else { PhraseKind::Verse };
            let phrases =
                (0..n.div_ceil(8)).map(|k| Phrase { start: (k * 8) as f64 * bar, kind: kind(k), energy: 0 }).collect();
            let vocal = |i: usize| if i >= 8 && i % 8 < 7 { 0.9 } else { 0.0 };
            let bars = (0..n).map(|i| super::super::Bar { energy: 0.6, bass: 0.5, bright: 0.5, vocal: vocal(i) });
            Aura { bpm, grid: true, confidence, bar, phrases, bars: bars.collect(), stems: true, ..bare(length) }
        };
        let (a, b) = (song(86.0, 0.42, 133.0), song(97.1, 0.0, 164.5));
        let played = super::super::timing::Played { entered: 45.0, now: 56.5, setting: 0, hook: 0.0 };
        let known = Known { played, stems_pace: Some(2.0), ..Known::default() };
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        for s in 1..6 {
            let all = candidates(&a, &b, &ctx, &mut s.clone());
            let n = |f: &dyn Fn(&Plan) -> bool| all.iter().filter(|(p, _)| f(p)).count();
            let counts = [
                all.len(),
                n(&|p| safe(&a, &b, p)),
                n(&|p| safe(&a, &b, p) && in_time(&a, &b, p)),
                n(&|p| safe(&a, &b, p) && in_time(&a, &b, p) && timed(&a, &b, p, &ctx)),
            ];
            let pool: Vec<(Plan, f32)> = all
                .into_iter()
                .filter(|(p, _)| safe(&a, &b, p) && in_time(&a, &b, p) && timed(&a, &b, p, &ctx))
                .collect();
            let picked = pick(&a, &b, &ctx, s, &pool).map(|r| r.0);
            // Rapped over every bar, no filter out lands late enough on A's form: the cut is the last resort.
            assert!(
                matches!(picked, Some(Recipe::Filter | Recipe::QuickCut | Recipe::StemHandoff)),
                "{counts:?} {picked:?}"
            );
            let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
            assert!(matches!(p.kind, Kind::FilterExit | Kind::DropCut), "{}", compose::describe(&p));
            assert!(p.rate == [0.0; 2] && !crate::flow::throws_echo(&p), "{p:?}");
            if p.kind == Kind::DropCut {
                let end = p.out_at + p.bars * a.bar;
                assert!(a.phrases.iter().any(|x| (x.start - end).abs() < a.bar * 0.5), "on A's phrase end: {end}");
            }
        }
    }

    /// The owner's log: ORES at 173.2 (grid 0.95) into Katsiki at 101 (grid 0.98), 16.6% apart by half time, got
    /// 'drop cut 2b' at 5.83. Two sure grids that far apart meet in a ramped blend of eight bars or more.
    #[test]
    fn a_tempo_gap_pair_blends_with_a_ramp_not_a_cut() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let song = |bpm: f64, confidence: f32, length: f64| {
            let bar = 240.0 / bpm;
            let n = (length / bar) as usize;
            let kind = |k: usize| if k == 0 { PhraseKind::Intro } else { PhraseKind::Drop };
            let phrases = (0..n / 16).map(|k| Phrase { start: (k * 16) as f64 * bar, kind: kind(k), energy: 0 });
            let bars = (0..n).map(|_| super::super::Bar { energy: 0.7, bass: 0.5, bright: 0.5, vocal: 0.0 });
            Aura { bpm, grid: true, confidence, bar, phrases: phrases.collect(), bars: bars.collect(), ..bare(length) }
        };
        let (a, b) = (song(173.2, 0.95, 207.0), song(101.0, 0.98, 200.0));
        assert!(together(&a, &b), "half time meets within the ramp");
        let known = Known::default();
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        for s in 1..12 {
            let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
            assert!(!p.kind.cut() && !crate::flow::throws_echo(&p), "{}", compose::describe(&p));
            assert!(p.bars >= 8.0, "{}", compose::describe(&p));
            if p.kind.blend() {
                assert!(p.rate != [0.0; 2], "a ramp bends them to meet: {p:?}");
                let (ta, tb) = (a.bpm * (1.0 + p.rate[0]), 2.0 * b.bpm * (1.0 + p.rate[1]));
                assert!((ta - tb).abs() < 0.05, "{ta} {tb}");
            }
        }
    }

    /// The owner: no echo in any Flow transition. Close, ramped, far, unsure, whole-played and hand-picked pairs
    /// alike never get an echo craft.
    #[test]
    fn flow_never_picks_an_echo_craft() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let song = |bpm: f64, confidence: f32, meter: u8| {
            let bar = 240.0 / bpm;
            let phrases = (0..6).map(|k| Phrase { start: (k * 16) as f64 * bar, kind: PhraseKind::Drop, energy: 0 });
            let bars = (0..96).map(|i| super::super::Bar {
                energy: 0.6,
                bass: 0.5,
                bright: 0.5,
                vocal: if i % 8 < 5 { 0.8 } else { 0.0 },
            });
            Aura {
                bpm,
                grid: true,
                confidence,
                bar,
                meter,
                phrases: phrases.collect(),
                bars: bars.collect(),
                ..bare(96.0 * bar)
            }
        };
        let pairs = [
            (song(124.0, 0.9, 4), song(126.0, 0.9, 4)),
            (song(173.2, 0.95, 4), song(101.0, 0.98, 4)),
            (song(100.0, 0.9, 4), song(140.0, 0.9, 4)),
            (song(86.0, 0.42, 4), song(97.1, 0.0, 4)),
            (song(120.0, 0.9, 9), song(121.0, 0.9, 4)),
        ];
        let known = Known::default();
        for (a, b) in pairs {
            for s in 1..10 {
                let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
                let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
                assert!(!crate::flow::throws_echo(&p) && Recipe::of(&p) != Some(Recipe::EchoThrow), "{p:?}");
                let hand = Ctx { last: None, at: Some(a.length * 0.6), lyric: &[], known: &known };
                let q = choose_with(&mut Brain::default(), &a, &b, &hand, s);
                assert!(!crate::flow::throws_echo(&q), "a hand pick: {q:?}");
                assert_eq!(crate::flow::moves(&p, p.bars * 0.9).echo, 0.0, "{p:?}");
            }
        }
    }

    /// Songs 2.5% apart, either grid unsure (0.26 against 1.00 in the log), sung past an instrumental intro:
    /// some plan holds, none falls back.
    #[test]
    fn close_songs_on_an_unsure_grid_get_a_plan() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let song = |bpm: f64, confidence: f32, sung: bool| {
            let bar = 240.0 / bpm;
            let kind = |k: usize| if k == 0 { PhraseKind::Intro } else { PhraseKind::Drop };
            let phrases = (0..5).map(|k| Phrase { start: (k * 16) as f64 * bar, kind: kind(k), energy: 0 }).collect();
            let vocal = |i: usize| if sung && i >= 16 && i % 8 < 6 { 0.9 } else { 0.0 };
            let bars = (0..80).map(|i| super::super::Bar { energy: 0.6, bass: 0.5, bright: 0.5, vocal: vocal(i) });
            Aura { bpm, grid: true, confidence, bar, phrases, bars: bars.collect(), ..bare(80.0 * bar) }
        };
        let mut failed = Vec::new();
        for (ca, cb) in [(1.0, 0.26), (0.26, 1.0), (0.26, 0.26)] {
            for sung in [false, true] {
                for (a, b) in
                    [(song(123.3, ca, sung), song(126.4, cb, sung)), (song(126.4, ca, sung), song(123.3, cb, sung))]
                {
                    let known = Known::default();
                    let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
                    for s in 1..4 {
                        let all = candidates(&a, &b, &ctx, &mut s.clone());
                        let n = |f: &dyn Fn(&Plan) -> bool| all.iter().filter(|(p, _)| f(p)).count();
                        let counts = [
                            all.len(),
                            n(&|p| safe(&a, &b, p)),
                            n(&|p| safe(&a, &b, p) && in_time(&a, &b, p)),
                            n(&|p| safe(&a, &b, p) && in_time(&a, &b, p) && timed(&a, &b, p, &ctx)),
                        ];
                        let pool: Vec<(Plan, f32)> = all
                            .into_iter()
                            .filter(|(p, _)| safe(&a, &b, p) && in_time(&a, &b, p) && timed(&a, &b, p, &ctx))
                            .collect();
                        let held = match pick(&a, &b, &ctx, s, &pool) {
                            Some((r, bars, _, need)) => pool.iter().any(|(p, _)| {
                                r.fits(p, bars) && super::super::craft::mids(&a, &b, p, known.lyrics) <= need
                            }),
                            None => pool.iter().any(|(p, _)| plain(&a, &b, p, false)),
                        };
                        if !held {
                            failed.push((a.bpm, ca, cb, sung, s, counts));
                        }
                    }
                }
            }
        }
        assert!(failed.is_empty(), "no candidate held (bpm, grids, sung, seed, counts): {failed:?}");
    }

    /// The fallback between songs off one beat filters A out, B entered where it may be, nothing bent.
    #[test]
    fn fallback_off_one_beat_filters_a_out() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let song = |bpm: f64, first: f64| {
            let bar = 240.0 / bpm;
            let kind = |k: usize| if k == 0 { PhraseKind::Intro } else { PhraseKind::Drop };
            let phrases = (0..6).map(|k| Phrase { start: first + (k * 8) as f64 * bar, kind: kind(k), energy: 0 });
            Aura {
                bpm,
                grid: true,
                confidence: 1.0,
                bar,
                first,
                phrases: phrases.collect(),
                ..bare(first + 48.0 * bar)
            }
        };
        let (a, b) = (song(100.0, 0.0), song(140.0, 0.31));
        let known = Known::default();
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        let p = fallback(&a, &b, &ctx, &mut 1);
        assert_eq!(p.kind, Kind::FilterExit, "off one beat A is filtered out, never cut by the fallback");
        assert!(super::super::timing::in_ok(&b, p.in_at) && p.rate == [0.0; 2], "{p:?}");
    }

    /// The log's 'planned again, the new analysis broke it' on the same tempos and grids: a plan that held on
    /// neither reading is kept; one the new reading unhears is made again.
    #[test]
    fn only_a_new_reading_breaks_a_plan() {
        use super::super::timing::tests::bare;
        let song = |bpm: f64, confidence: f32| Aura { bpm, grid: true, confidence, bar: 240.0 / bpm, ..bare(180.0) };
        let (a, b) = (song(98.9, 0.6), song(102.0, 0.6));
        let p = Plan { out_at: -1.0, ..shape(&a, &b, Kind::DropCut, &mut 1) };
        let mut later = b.clone();
        later.confidence = 0.9;
        assert!(!holds(&a, &later, &p) && !broke((&a, &b), (&a, &later), &p), "heard alike: kept");
        later.confidence = 0.1;
        assert!(broke((&a, &b), (&a, &later), &p), "B's beat no longer heard: planned again");
    }

    /// The log's '[(134.6, 188.4), (133.2, 185.4)] -> the same': phrases refined in energy or by float noise
    /// alone are the same form, so a fallback on them is kept; a line that moved is a new reading.
    #[test]
    fn refined_phrases_on_one_grid_replan_nothing() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let song = |bpm: f64, length: f64| {
            let bar = 240.0 / bpm;
            let phrases = (0..6).map(|k| Phrase { start: (k * 8) as f64 * bar, kind: PhraseKind::Drop, energy: 0 });
            Aura { bpm, grid: true, confidence: 0.6, bar, phrases: phrases.collect(), ..bare(length) }
        };
        let (a, b) = (song(134.6, 188.4), song(133.2, 185.4));
        let p = Plan { out_at: -1.0, ..shape(&a, &b, Kind::DropCut, &mut 1) };
        let mut later = b.clone();
        for x in &mut later.phrases {
            x.energy = 3;
            x.start += 1e-4;
        }
        assert!(!holds(&a, &b, &p) && !broke((&a, &b), (&a, &later), &p), "same lines: kept");
        later.phrases[2].start += 2.0;
        assert!(broke((&a, &b), (&a, &later), &p), "a line moved: planned again");
    }

    /// The log's ISOS 133.3 into KOUKLA 136.4, 2.3% apart on grids 0.01/0.92: an 8-bar EQ blend, not the echo.
    #[test]
    fn close_pair_on_an_unsure_grid_blends() {
        use super::super::timing::tests::bare;
        let song = |bpm: f64, confidence: f32| Aura { bpm, grid: true, confidence, bar: 240.0 / bpm, ..bare(200.0) };
        let (a, b) = (song(133.3, 0.01), song(136.4, 0.92));
        let p = Plan { bars: 8.0, ..shape(&a, &b, Kind::LongBlend, &mut 1) };
        assert!(near(&a, &b) && in_time(&a, &b, &p));
    }

    /// The log's pairs 2-3% apart, B's grid fit 0.00 and 0.06 but its tempo the catalogue's, and B's grid on
    /// another metric level (Thelei Tattoo 93.3 for 140, Beverly Hills 134.6 for 100 at 0.96): each a
    /// beat-mixed blend riding the tempo, never the fallback's drop cut.
    #[test]
    fn catalogue_confirmed_close_pairs_blend() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let song = |bpm: f64, confidence: f32, cat: f64, length: f64| {
            let bar = 240.0 / bpm;
            let n = (length / bar) as usize;
            let kind = |k: usize| match k {
                0 => PhraseKind::Intro,
                k if k % 2 == 0 => PhraseKind::Drop,
                _ => PhraseKind::Build,
            };
            let phrases =
                (0..n / 8).map(|k| Phrase { start: (k * 8) as f64 * bar, kind: kind(k), energy: 0 }).collect();
            let vocal = |i: usize| if i >= 8 && i % 8 < 6 { 0.9 } else { 0.0 };
            let bars = (0..n).map(|i| super::super::Bar { energy: 0.6, bass: 0.5, bright: 0.5, vocal: vocal(i) });
            let mut a = Aura { bpm, grid: true, confidence, bar, phrases, bars: bars.collect(), ..bare(length) };
            super::super::perceive::confirm(&mut a, cat);
            a
        };
        let pairs = [
            (song(97.0, 0.96, 0.0, 197.0), song(98.9, 0.0, 99.0, 177.0)),
            (song(98.9, 0.0, 99.0, 177.0), song(102.0, 0.06, 102.0, 193.0)),
            (song(140.1, 0.88, 140.0, 197.0), song(93.3, 0.36, 140.0, 177.0)),
            (song(97.1, 0.9, 97.0, 197.0), song(134.6, 0.96, 100.0, 193.0)),
        ];
        let mut failed = Vec::new();
        for (a, b) in &pairs {
            assert!(together(a, b) && !unheard(a, b), "{} {}", a.confidence, b.confidence);
            let played = super::super::timing::Played { entered: 0.0, now: 27.0, setting: 0, hook: 51.0 };
            let known = Known { played, ..Known::default() };
            let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
            for s in 1..6 {
                let pool: Vec<(Plan, f32)> = candidates(a, b, &ctx, &mut s.clone())
                    .into_iter()
                    .filter(|(p, _)| safe(a, b, p) && in_time(a, b, p) && timed(a, b, p, &ctx))
                    .collect();
                let held = pick(a, b, &ctx, s, &pool).is_some_and(|(r, bars, _, need)| {
                    pool.iter()
                        .any(|(p, _)| r.fits(p, bars) && super::super::craft::mids(a, b, p, known.lyrics) <= need)
                });
                let p = choose_with(&mut Brain::default(), a, b, &ctx, s);
                if !held || p.kind.cut() || p.kind == Kind::EchoOut {
                    failed.push((a.bpm, b.bpm, s, held, p.kind, pick(a, b, &ctx, s, &pool).map(|x| (x.0, x.1, x.3))));
                }
            }
        }
        assert!(failed.is_empty(), "not blended (bpm a, b, seed, held, kind): {failed:?}");
    }

    /// Two songs a tempo apart, an instrumental intro on B: with stems A's voice rides B's last bar alone and is
    /// cut on the 1; B's quiet bar takes A's drums instead when A does not sing.
    #[test]
    fn apart_songs_hand_over_on_a_stem() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let song = |bpm: f64, sung: bool| {
            let bar = 240.0 / bpm;
            let kind = |k: usize| if k == 0 { PhraseKind::Intro } else { PhraseKind::Drop };
            let phrases = (0..7).map(|k| Phrase { start: (k * 16) as f64 * bar, kind: kind(k), energy: 0 }).collect();
            let at = |i: usize| super::super::Bar {
                energy: if i < 16 { 0.1 } else { 0.6 },
                bass: 0.5,
                bright: 0.5,
                vocal: if sung { 0.9 } else { 0.0 },
            };
            Aura {
                bpm,
                grid: true,
                confidence: 0.9,
                bar,
                phrases,
                bars: (0..112).map(at).collect(),
                stems: true,
                ..bare(112.0 * bar)
            }
        };
        let (a, b) = (song(120.0, true), song(140.0, false));
        let known = Known::default();
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        let mut rode = false;
        // 16.7% apart the pair meets in a ramped blend; a handoff is a cut, the last resort, so it is looked for
        // among the plans that hold rather than drawn.
        for s in 1..24 {
            let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
            assert!(musical(&a, &b, &p) && p.rate.iter().all(|r| r.abs() <= crate::flow::RAMP_CAP + 1e-9), "{p:?}");
            let held = candidates(&a, &b, &ctx, &mut s.clone()).into_iter().map(|(p, _)| p);
            let held: Vec<Plan> =
                held.filter(|p| safe(&a, &b, p) && in_time(&a, &b, p) && timed(&a, &b, p, &ctx)).collect();
            for p in held.into_iter().filter(|p| Recipe::of(p) == Some(Recipe::StemHandoff)) {
                assert!(p.rate == [0.0; 2], "{p:?}");
                rode = true;
                assert_eq!(p.ride, Some(VOCAL), "{p:?}");
                let m = super::super::moves(&p, p.bars - 0.5);
                assert!(m.fade > 0.0 && m.fade < 1.0 && m.stems[0][..3].iter().all(|&g| g == 0.0), "{m:?}");
                assert!(m.stems[0][3] > 0.0 && super::super::moves(&p, p.bars).fade == 1.0);
            }
        }
        assert!(rode, "no stem handoff drawn");
        // Stems that cannot be made before A's last line: no plan leans on them.
        let late = Known { stems_pace: Some(0.0), ..Known::default() };
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &late };
        for s in 1..8 {
            assert!(!choose_with(&mut Brain::default(), &a, &b, &ctx, s).stems);
        }
        let (dry, intro) = (song(120.0, false), song(140.0, false));
        let p = Plan {
            kind: Kind::DropCut,
            bars: 2.0,
            stems: true,
            in_at: 14.0 * intro.bar,
            ..shape(&dry, &intro, Kind::DropCut, &mut 3)
        };
        assert_eq!(ride(&dry, &intro, &p), Some(DRUMS));
        assert_eq!(ride(&dry, &intro, &Plan { stems: false, ..p }), None);
        // Not made in time, the handoff is the cut it rode on.
        let q = super::super::unstemmed(&Plan { ride: Some(DRUMS), ..p });
        assert_eq!(Recipe::of(&q), Some(Recipe::QuickCut));
        assert!(!q.stems && super::super::moves(&q, q.bars - 0.5).fade == 0.0);
    }

    /// Apart songs with a form roll A's last beats under a rising filter, B on its line at the window's end.
    #[test]
    fn apart_songs_roll_into_a_cut_on_the_drop() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let song = |bpm: f64| {
            let bar = 240.0 / bpm;
            let kind = |k: usize| if k == 0 { PhraseKind::Intro } else { PhraseKind::Drop };
            let phrases = (0..7).map(|k| Phrase { start: (k * 16) as f64 * bar, kind: kind(k), energy: 0 }).collect();
            let bars = vec![super::super::Bar { energy: 0.6, bass: 0.5, bright: 0.5, vocal: 0.0 }; 112];
            Aura { bpm, grid: true, confidence: 0.9, bar, phrases, bars, ..bare(112.0 * bar) }
        };
        let (a, b) = (song(120.0), song(140.0));
        let known = Known::default();
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        let mut rolled = false;
        // A cut is the last resort, so the roll is looked for among the plans that hold rather than drawn.
        for s in 1..24 {
            let held = candidates(&a, &b, &ctx, &mut s.clone()).into_iter().map(|(p, _)| p);
            let held = held.filter(|p| safe(&a, &b, p) && in_time(&a, &b, p) && timed(&a, &b, p, &ctx));
            for p in held.filter(|p| Recipe::of(p) == Some(Recipe::RollCut)) {
                rolled = true;
                let drop = p.in_at + p.bars * b.bar;
                assert!(step_line(&b, drop, 4.0), "B lands on its line on the cut: {p:?}");
                let before = super::super::moves(&p, p.bars - 0.1);
                assert!(before.roll > 0.0 && before.filter > 0.0 && before.fade == 0.0, "{before:?}");
                assert_eq!(super::super::moves(&p, p.bars).fade, 1.0);
            }
        }
        assert!(rolled, "no roll into a cut drawn");
    }

    /// Two house songs a tempo apart blend from A's section or 16-bar line, B on its intro's 16-bar line.
    #[test]
    fn a_blend_leaves_and_enters_on_the_form() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let bar = 240.0 / 124.0;
        let form =
            [(0, PhraseKind::Intro), (16, PhraseKind::Drop), (64, PhraseKind::Breakdown), (80, PhraseKind::Drop)];
        let mut phrases: Vec<Phrase> =
            form.iter().map(|&(b, kind)| Phrase { start: f64::from(b) * bar, kind, energy: 0 }).collect();
        phrases.push(Phrase { start: 112.0 * bar, kind: PhraseKind::Outro, energy: 0 });
        let song = Aura { bpm: 124.0, grid: true, confidence: 0.9, bar, phrases, ..bare(128.0 * bar) };
        for s in 1..6 {
            let known = Known::default();
            let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
            let p = choose_with(&mut Brain::default(), &song, &song, &ctx, s);
            assert!(!p.kind.cut() && p.kind != Kind::EchoOut, "{p:?}");
            assert!(on_line(&song, p.out_at) || step_line(&song, p.out_at, PHRASE_BARS), "{p:?}");
            assert!(p.in_at <= 0.05 || step_line(&song, p.in_at, 4.0), "{p:?}");
            assert!(p.out_at / song.length > 0.5, "{p:?}");
        }
    }

    #[test]
    fn a_replan_keeps_its_family_unless_another_is_clearly_better() {
        let bare = crate::flow::timing::tests::bare;
        let plan = |kind| shape(&bare(200.0), &bare(200.0), kind, &mut 1);
        let mut s = vec![(1.0, plan(Kind::EchoOut), [0.0; NF]), (0.9, plan(Kind::Fade), [0.0; NF])];
        keep_family(&mut s, Kind::Fade);
        assert_eq!(s[0].1.kind, Kind::Fade);
        let mut s = vec![(2.0, plan(Kind::EchoOut), [0.0; NF]), (0.9, plan(Kind::Fade), [0.0; NF])];
        keep_family(&mut s, Kind::Fade);
        assert_eq!(s[0].1.kind, Kind::EchoOut);
    }

    #[test]
    fn names_match_the_priors() {
        assert_eq!(NAMES.len(), PRIOR.len());
        assert_eq!(NAMES[BASE + 1 + Family::Noise.index()], "fx_noise");
        assert_eq!(NAMES[BASE + 25], "pat_place");
        assert_eq!(NAMES[BASE + 26], "loop");
        assert_eq!(NAMES[BASE + 46], "stab_fit");
        assert_eq!(NAMES[BASE + 47], "loop_sample");
    }

    #[test]
    fn greek_songs_follow_their_table() {
        use super::super::greek::{Song, find, prior};
        use super::super::timing::tests::bare;
        let trap = find("GRPA12200265", "", "").unwrap();
        let zeibekiko = find("", "Dionysis Savvopoulos", "Zeimpekiko").unwrap();
        let kapsoura = find("", "Βασίλης Καρράς", "Απορώ").unwrap();
        let tsifteteli = find("", "KG", "Tsifteteli").unwrap();
        let said = (trap.genre.as_str(), zeibekiko.meter, kapsoura.genre.as_str(), tsifteteli.dance.as_str());
        assert_eq!(said, ("trap", 9, "kapsoura", "tsifteteli"));
        assert_eq!(prior().felt(&trap.genre, 140.0), 70.0);
        let song = |s: &Song, bpm: f64| Aura {
            bpm,
            grid: true,
            confidence: 0.9,
            bar: 240.0 / bpm,
            meter: if s.odd() { s.meter } else { 4 },
            genre: Some(s.genre.clone()),
            ..bare(240.0)
        };
        let known = Known::default();
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        // Into or out of a zeibekiko or a kapsoura: A filtered out on its last line, nothing bent.
        let pairs = [
            (song(tsifteteli, 100.0), song(zeibekiko, 100.0)),
            (song(trap, 140.0), song(kapsoura, 140.0)),
            (song(kapsoura, 70.0), song(trap, 70.0)),
        ];
        for (a, b) in pairs {
            for s in 1..6 {
                let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
                assert_eq!((p.kind, p.rate), (Kind::FilterExit, [0.0; 2]), "{p:?}");
                assert!(p.bars <= crate::flow::ECHO_LEAST && (p.out_at - whole_exit(&a)).abs() < a.bar * 0.5, "{p:?}");
            }
        }
        let pop = Aura { genre: Some("pop".into()), ..song(trap, 141.0) };
        assert!(together(&song(trap, 140.0), &song(trap, 141.0)) && together(&song(trap, 140.0), &pop));
        let (a, b) = (song(trap, 140.0), song(trap, 141.0));
        for s in 1..6 {
            let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
            assert!(!p.kind.blend() || p.bars <= 8.0, "trap blends 4-8 bars: {p:?}");
        }
    }

    /// A 4:18 song at 124 into one at 126, phrases every 16 bars, sung but for each 8's first two bars.
    fn owner_pair(bars_read: usize, phrased: bool) -> (Aura, Aura) {
        use super::super::Bar;
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let bar = 240.0 / 124.0;
        let n = (258.0 / bar) as usize;
        let phrases = (0..n / 16).map(|i| Phrase { start: (i * 16) as f64 * bar, kind: PhraseKind::Drop, energy: 0 });
        let bars: Vec<Bar> = (0..bars_read.min(n))
            .map(|i| Bar { energy: 0.8, bass: 0.4, bright: 0.2, vocal: if i % 8 < 2 { 0.0 } else { 1.0 } })
            .collect();
        let phrases = if phrased { phrases.collect() } else { Vec::new() };
        let a = Aura { bpm: 124.0, grid: true, confidence: 0.9, bar, phrases, bars, ..bare(258.0) };
        let mut b = Aura { bpm: 126.0, bar: 240.0 / 126.0, ..a.clone() };
        b.bars.iter_mut().take(16).for_each(|x| x.vocal = 0.0);
        (a, b)
    }

    /// The owner's 'flow exit: A at 0:22 of 4:18' and 'craft plain: no recipe has a plan here' on songs still
    /// decoding: A plays at least real DJs' 65% floor, and a recipe plays the mix, its waveform whole or not.
    #[test]
    fn a_song_still_decoding_plays_most_of_itself_and_gets_a_recipe() {
        for (read, phrased) in [(usize::MAX, true), (32, true), (32, false), (usize::MAX, false)] {
            let (a, b) = owner_pair(read, phrased);
            for s in 1..8 {
                let known = Known::default();
                let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
                let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
                let gone = if p.kind.cut() { p.out_at + p.bars * a.bar } else { p.out_at };
                let case = format!("read {read}, phrased {phrased}, seed {s}: {p:?}");
                assert!(gone >= 0.65 * a.length - 1e-3, "left at {gone:.0} of {:.0} s, {case}", a.length);
                assert!(Recipe::of(&p).is_some(), "no recipe, {case}");
            }
        }
    }

    /// The log's 'the player mixes into deck 0 now' then 'mix done in ~1 s': a tapped song comes in over four
    /// seconds at least, never by a cut.
    #[test]
    fn a_tapped_song_blends_in_over_seconds() {
        for read in [usize::MAX, 32] {
            let (a, mut b) = owner_pair(read, true);
            for far in [false, true] {
                if far {
                    b.bpm = 150.0;
                    b.bar = 240.0 / 150.0;
                }
                for s in 1..6 {
                    let known = Known::default();
                    let ctx = Ctx { last: None, at: Some(60.0), lyric: &[], known: &known };
                    let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
                    assert!(!p.kind.cut() && p.bars * a.bar >= 4.0 - 1e-6, "far {far}, seed {s}: {p:?}");
                }
            }
        }
    }

    /// The log's 'planned again, the new analysis broke it ([(113.0, 237.0), ..] -> [same])': the line names
    /// what the new reading changed, never the grids both readings share.
    #[test]
    fn a_replan_names_what_the_new_reading_changed() {
        let (a, b) = owner_pair(usize::MAX, true);
        let mut later = b.clone();
        later.phrases.truncate(3);
        let why = what_broke((&a, &b), (&a, &later));
        assert!(why.contains("B's phrases") && !why.contains("A's"), "{why}");
        assert_eq!(what_broke((&a, &b), (&a, &b)), "its lyrics or stems");
        let (part, _) = owner_pair(32, true);
        assert_eq!(part.heard_end(), part.length, "bars read part way say nothing of the end");
    }

    /// Close tempos on heard grids get a recipe, never a plain echo, and its swap is off the sung bars.
    #[test]
    fn close_tempos_get_a_recipe_that_swaps_off_the_singing() {
        use super::super::Bar;
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let bar = 240.0 / 124.0;
        let phrases = (0..8).map(|i| Phrase { start: f64::from(i * 16) * bar, kind: PhraseKind::Drop, energy: 0 });
        // Sung but for the first bar of each 8: every swap must fall in a gap.
        let bars: Vec<Bar> = (0..128)
            .map(|i| Bar { energy: 0.8, bass: 0.4, bright: 0.2, vocal: if i % 8 < 2 { 0.0 } else { 1.0 } })
            .collect();
        let song = Aura {
            bpm: 124.0,
            grid: true,
            confidence: 0.9,
            bar,
            phrases: phrases.collect(),
            bars,
            ..bare(128.0 * bar)
        };
        // B's first 16 bars are its instrumental intro.
        let mut b = Aura { bpm: 126.0, ..song.clone() };
        b.bars.iter_mut().take(16).for_each(|x| x.vocal = 0.0);
        let mut kinds = Vec::new();
        for s in 1..12 {
            let known = Known::default();
            let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
            let p = choose_with(&mut Brain::default(), &song, &b, &ctx, s);
            if !kinds.contains(&Recipe::of(&p)) {
                kinds.push(Recipe::of(&p));
            }
            assert!(super::super::craft::clear(&song, &b, &p, [None; 2]), "{p:?}");
            assert!(Recipe::of(&p).is_some(), "{p:?}");
        }
        // Close tempos blend: the echo is the last resort.
        assert!(!kinds.contains(&Some(Recipe::EchoThrow)), "{kinds:?}");
    }

    /// Songs at one tempo blend even on unsure grids, short and without stems.
    #[test]
    fn one_tempo_blends_on_an_unsure_grid() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let bar = 240.0 / 128.1;
        let phrases = (0..8).map(|i| Phrase { start: f64::from(i * 16) * bar, kind: PhraseKind::Drop, energy: 0 });
        let a = Aura { bpm: 128.1, grid: true, confidence: 0.27, bar, phrases: phrases.collect(), ..bare(128.0 * bar) };
        let b = Aura { bpm: 126.0, confidence: 0.61, ..a.clone() };
        let known = Known::default();
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        let p = choose_with(&mut Brain::default(), &a, &b, &ctx, 5);
        assert!(p.kind == Kind::LongBlend && p.bars <= 8.0, "{p:?}");
        let echo = Plan { kind: Kind::EchoOut, ..p };
        assert!(!holds(&a, &b, &echo), "an echo-out between one-tempo songs is replanned");
    }

    /// The owner's log: 170 on a sure grid into 171.6 on an unsure one, both with stems, trap: a blend, no echo.
    #[test]
    fn a_close_pair_on_an_unsure_grid_blends_with_stems() {
        use super::super::Bar;
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let song = |bpm: f64, conf: f32, len: f64, sung: bool| {
            let bar = 240.0 / bpm;
            let n = (len / bar) as usize;
            let phrases =
                (0..n / 16).map(|i| Phrase { start: (i * 16) as f64 * bar, kind: PhraseKind::Drop, energy: 0 });
            let bars = (0..n)
                .map(|i| Bar { energy: 0.8, bass: 0.4, bright: 0.2, vocal: if sung && i % 8 < 6 { 1.0 } else { 0.0 } })
                .collect();
            Aura {
                bpm,
                grid: true,
                confidence: conf,
                bar,
                stems: true,
                genre: Some("trap".into()),
                phrases: phrases.collect(),
                bars,
                ..bare(len)
            }
        };
        let (a, b) = (song(170.0, 0.75, 158.0, true), song(171.6, 0.42, 133.0, false));
        let known = Known::default();
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        for s in 1..12 {
            let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
            assert!(p.kind.blend(), "seed {s}: {p:?}");
        }
        // Replanned as the clock moves on and stems come slow: the held plan stays unless beaten.
        let mut br = Brain::default();
        let first = choose_with(&mut br, &a, &b, &ctx, 3);
        let played = super::super::timing::Played { now: 0.3, ..Default::default() };
        let later = Known { played, stems_pace: Some(0.01), ..Default::default() };
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &later };
        for _ in 0..3 {
            let p = choose_with(&mut br, &a, &b, &ctx, 3);
            assert!(first.stems || (p.kind, p.out_at, p.in_at) == (first.kind, first.out_at, first.in_at), "{p:?}");
        }
    }

    /// A song picked by hand mixes in fast: within 8 bars, at most 4 long, a blend when the beats meet.
    #[test]
    fn a_hand_pick_mixes_in_fast_on_a_line() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let bar = 240.0 / 124.0;
        let phrases = (0..8).map(|i| Phrase { start: f64::from(i * 16) * bar, kind: PhraseKind::Drop, energy: 0 });
        let a = Aura { bpm: 124.0, grid: true, confidence: 0.9, bar, phrases: phrases.collect(), ..bare(128.0 * bar) };
        let far = Aura { bpm: 98.0, bar: 240.0 / 98.0, ..a.clone() };
        let known = Known::default();
        let at = 41.0 * bar + 0.3;
        let ctx = Ctx { last: None, at: Some(at), lyric: &[], known: &known };
        for (b, blend) in [(&a, true), (&far, false)] {
            let p = choose_with(&mut Brain::default(), &a, b, &ctx, 7);
            let wait = (p.out_at - at) / bar;
            assert!((0.0..=HAND_WAIT + 1.0).contains(&wait) && p.bars <= HAND_MOST, "{p:?}");
            assert_eq!(p.kind == Kind::LongBlend, blend, "{p:?}");
        }
    }

    /// Bonnie (170) into MIAMI (171.6) entered B at 0:45, a 16-bar line inside a 32-bar verse: B comes in only
    /// at its start or its intro's end.
    #[test]
    fn b_never_enters_inside_a_phrase() {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let song = |bpm: f64, length: f64| {
            let bar = 240.0 / bpm;
            let kinds =
                [(0, PhraseKind::Intro), (16, PhraseKind::Verse), (48, PhraseKind::Chorus), (64, PhraseKind::Verse)];
            let phrases = kinds.iter().map(|&(k, kind)| Phrase { start: k as f64 * bar, kind, energy: 0 }).collect();
            let n = (length / bar) as usize;
            let bars = (0..n).map(|_| super::super::Bar { energy: 0.6, bass: 0.5, bright: 0.5, vocal: 0.0 });
            Aura { bpm, grid: true, confidence: 0.9, bar, phrases, bars: bars.collect(), ..bare(length) }
        };
        let (a, b) = (song(170.0, 158.0), song(171.6, 133.0));
        assert!(!entry_ok(&b, 32.0 * b.bar, None), "0:45 is inside the verse");
        assert!(entry_ok(&b, 16.0 * b.bar, None) && entry_ok(&b, 0.0, None));
        let known = Known {
            played: super::super::timing::Played { entered: 0.0, now: 60.0, setting: 0, hook: 0.0 },
            ..Known::default()
        };
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        for s in 1..6 {
            let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
            let heard = if p.kind.cut() { p.in_at + p.bars * b.bar } else { p.in_at };
            assert!(entry_ok(&b, heard, None), "B heard from {heard:.2} s: {p:?}");
        }
    }

    /// A house song of `bpm` in `key` (tonic, minor), sung over its body when `sung`, its last 32 bars dying out
    /// when `dead`, for the effect-rate tests.
    fn rate_song(bpm: f64, key: (u8, bool), sung: bool, dead: bool, genre: &str) -> Aura {
        use super::super::timing::tests::bare;
        use djsugar_engine::phrases::Phrase;
        let bar = 240.0 / bpm;
        let length = 240.0;
        let n = (length / bar) as usize;
        let kind = |k: usize| if k == 0 { PhraseKind::Intro } else { PhraseKind::Verse };
        let phrases = (0..n.div_ceil(8)).map(|k| Phrase { start: (k * 8) as f64 * bar, kind: kind(k), energy: 0 });
        let bars = (0..n).map(|i| {
            let energy = if dead && i + 32 >= n { 0.15 } else { 0.7 };
            let vocal = if sung && i >= 8 { 0.9 } else { 0.0 };
            super::super::Bar { energy, bass: 0.5, bright: 0.4, vocal }
        });
        Aura {
            bpm,
            grid: true,
            confidence: 0.95,
            bar,
            key: Some(sugar_analysis::Key { tonic: key.0, minor: key.1 }),
            phrases: phrases.collect(),
            bars: bars.collect(),
            genre: Some(genre.to_string()),
            ..bare(length)
        }
    }

    /// The owner: how often an effect plays depends on the two songs. A same-key house pair at one tempo mostly
    /// gets a bare blend; a DnB pair a tritone apart with A dying out gets an effect or a loop more often.
    #[test]
    fn effects_follow_the_seam_not_one_rate() {
        use super::super::fx_rate::{Move as M, of};
        let known = Known::default();
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        let moves = |a: &Aura, b: &Aura| -> Vec<M> {
            (1..61).map(|s| of(&choose_with(&mut Brain::default(), a, b, &ctx, s))).collect()
        };
        let close = moves(
            &rate_song(124.0, (9, true), false, false, "house"),
            &rate_song(124.0, (9, true), false, false, "house"),
        );
        let far = moves(
            &rate_song(174.0, (9, true), false, true, "drum & bass"),
            &rate_song(174.0, (3, false), false, false, "drum & bass"),
        );
        let bare = close.iter().filter(|&&m| m == M::Nothing).count();
        assert!(bare > close.len() / 2, "close pair: {close:?}");
        let moved = |v: &[M]| v.iter().filter(|&&m| m != M::Nothing).count();
        assert!(moved(&far) > moved(&close), "far {far:?} close {close:?}");
        // The learned rate itself agrees: the far seam lifts it, the close one does not.
        let (a, b) =
            (rate_song(124.0, (9, true), false, true, "house"), rate_song(124.0, (9, true), false, false, "house"));
        let p = super::super::shape(&a, &b, Kind::LongBlend, &mut 3);
        let short = Plan { bars: 4.0, ..p };
        assert!(super::super::fx_rate::lift(&a, &b, &p) > super::super::fx_rate::lift(&a, &b, &short));
    }

    /// Both songs sung through the seam: no wash ever sits over the voice, and no echo effect is ever drawn.
    #[test]
    fn no_wash_over_a_voice_and_no_echo_effect() {
        let known = Known::default();
        let ctx = Ctx { last: None, at: None, lyric: &[], known: &known };
        let (a, b) = (rate_song(124.0, (9, true), true, false, "pop"), rate_song(124.0, (9, true), true, false, "pop"));
        for s in 1..21 {
            let p = choose_with(&mut Brain::default(), &a, &b, &ctx, s);
            assert!(super::super::fx_rate::allowed(&a, &b, &p), "{}", compose::describe(&p));
            assert!(p.fx.is_none_or(|f| f.info().family != Family::Delay), "{}", compose::describe(&p));
        }
        // A wash drawn over A's sung bars is refused, the same off the voice is let through.
        let base = super::super::shape(&a, &b, Kind::LongBlend, &mut 3);
        let mut seed = 11;
        let wash =
            (0..400).map(|_| fx::sample_fx(base.kind, base.bars, &mut seed)).find(|f| f.info().family == Family::Wash);
        let f = wash.expect("a wash in the table");
        let over = Plan { fx: Some(fx::FxMove { next: false, ..f }), ..base };
        assert!(!super::super::fx_rate::allowed(&a, &b, &over));
        let dry = rate_song(124.0, (9, true), false, false, "pop");
        assert!(super::super::fx_rate::allowed(&dry, &b, &Plan { fx: Some(fx::FxMove { next: false, ..f }), ..base }));
    }
}
