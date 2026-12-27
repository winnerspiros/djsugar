//! The critic (`flow_critic.rten`, odj's critic_v1_train.py): P(a real DJ's seam) for a plan, heard without a
//! render from both songs' spectra mixed by the plan's fader and EQ curves; it reorders Flow's top candidates.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use super::{Aura, Plan};

pub const NAME: &str = "flow_critic";
/// The judge (odj's judge_v2b.py): the critic's inputs, three members' scores out, trained on pairs (a real seam over
/// any render, a clean render over its own perturbed copies); read first where it is on hand.
pub const JUDGE: &str = "flow_judge";
const SR: f64 = 11025.0;
const N: usize = 2048;
const HOP: usize = 512;
pub const MELS: usize = 64;
const POOL: usize = 4;
/// Pooled coarse frames and fine frames of the 30 s clip, as the model takes them.
const FRAMES: usize = 160;
const FINE_N: usize = 512;
const FINE_HOP: usize = 128;
const FINE: usize = 2580;
const CLIP: f64 = 30.0;
/// The fine branch's bands, Hz.
const FINE_BANDS: [(f64, f64); 4] = [(30.0, 150.0), (150.0, 600.0), (600.0, 2500.0), (2500.0, 5500.0)];
/// Candidates the critic hears, its share of the score, and the time it may take for all of them.
const TOP: usize = 3;
const SHARE: f32 = 0.6;
const BUDGET: Duration = Duration::from_millis(250);
/// With the judge: more candidates heard before a transition, within about a second.
const JUDGE_TOP: usize = 6;
const JUDGE_BUDGET: Duration = Duration::from_millis(900);
/// Members further apart than this are unsure; their say counts half.
const SPLIT: f32 = 0.4;

/// A song's power per frame as the critic reads it: 64 HTK mel bands (30 to 5400 Hz) every 512 samples and four
/// bands every 128, both linear, so two songs' gains mix them before the decibels.
#[derive(Debug, Default)]
pub struct Heard {
    mel: Vec<[f32; MELS]>,
    fine: Vec<[f32; 4]>,
}

fn hann(n: usize) -> Vec<f64> {
    (0..n).map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / (n - 1) as f64).cos()).collect()
}

/// Power spectra of `x` in `n`-point Hann frames every `hop`.
fn powers(x: &[f32], n: usize, hop: usize, mut each: impl FnMut(&[f64])) {
    let w = hann(n);
    let cos: Vec<f64> = (0..n / 2).map(|k| (std::f64::consts::TAU * k as f64 / n as f64).cos()).collect();
    let sin: Vec<f64> = (0..n / 2).map(|k| (std::f64::consts::TAU * k as f64 / n as f64).sin()).collect();
    let (mut re, mut im, mut p) = (vec![0.0; n], vec![0.0; n], vec![0.0; n / 2 + 1]);
    let frames = if x.len() < n { 0 } else { 1 + (x.len() - n) / hop };
    for i in 0..frames {
        for (k, v) in re.iter_mut().enumerate() {
            *v = f64::from(x[i * hop + k]) * w[k];
        }
        im.fill(0.0);
        super::sound::fft(&mut re, &mut im, &cos, &sin);
        for (k, q) in p.iter_mut().enumerate() {
            *q = re[k] * re[k] + im[k] * im[k];
        }
        each(&p);
    }
}

/// The training script's mel bank: triangles on the HTK mel scale over the FFT's bins.
fn mel_bank() -> Vec<[f64; MELS]> {
    let m = |h: f64| 2595.0 * (1.0 + h / 700.0).log10();
    let inv = |x: f64| 700.0 * (10f64.powf(x / 2595.0) - 1.0);
    let pts: Vec<f64> =
        (0..MELS + 2).map(|i| inv(m(30.0) + (m(5400.0) - m(30.0)) * i as f64 / (MELS + 1) as f64)).collect();
    (0..=N / 2)
        .map(|b| {
            let f = b as f64 * SR / N as f64;
            std::array::from_fn(|i| {
                let (a, c, e) = (pts[i], pts[i + 1], pts[i + 2]);
                ((f - a) / (c - a)).min((e - f) / (e - c)).max(0.0)
            })
        })
        .collect()
}

/// Which EQ band (low, mid, high) a frequency is under.
fn eq_band(f: f64) -> usize {
    if f < 250.0 {
        0
    } else if f < 2500.0 {
        1
    } else {
        2
    }
}

impl Heard {
    /// Linear mel power per frame.
    pub fn mel(&self) -> &[[f32; MELS]] {
        &self.mel
    }

    /// From mono at 11025 Hz.
    pub fn read(x: &[f32]) -> Self {
        let bank = mel_bank();
        let mut h = Self::default();
        powers(x, N, HOP, |p| {
            let mut m = [0f64; MELS];
            for (q, w) in p.iter().zip(&bank) {
                for (o, w) in m.iter_mut().zip(w) {
                    *o += q * w;
                }
            }
            h.mel.push(m.map(|v| v as f32));
        });
        let band: Vec<Option<usize>> = (0..=FINE_N / 2)
            .map(|b| {
                let f = b as f64 * SR / FINE_N as f64;
                FINE_BANDS.iter().position(|&(lo, hi)| f >= lo && f < hi)
            })
            .collect();
        powers(x, FINE_N, FINE_HOP, |p| {
            let mut e = [0f64; 4];
            for (q, b) in p.iter().zip(&band) {
                if let Some(b) = *b {
                    e[b] += q;
                }
            }
            h.fine.push(e.map(|v| v as f32));
        });
        h
    }
}

/// B's speed synced to A, half and double time folded.
fn speed(a: &Aura, b: &Aura) -> f64 {
    if a.bpm <= 0.0 || b.bpm <= 0.0 {
        return 1.0;
    }
    let mut s = a.bpm / b.bpm;
    while s > 1.5 {
        s /= 2.0;
    }
    while s < 0.75 {
        s *= 2.0;
    }
    s
}

/// The engine's smooth crossfader gains for Flow's fade (0 the first song alone).
fn fader(fade: f32) -> [f32; 2] {
    let a = fade.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    [a.cos(), a.sin()].map(|g| (g * std::f32::consts::SQRT_2).min(1.0))
}

/// Each song's power gain at A's second `t`: the fader and the band's EQ, and where B is then (None before it plays).
fn gains(a: &Aura, p: &Plan, t: f64, band: usize, speed: f64) -> ([f32; 2], Option<f64>) {
    let x = ((t - p.out_at) / a.bar.max(1e-3)).clamp(0.0, p.bars);
    let m = super::moves(p, x);
    let [ga, gb] = fader(m.fade);
    let g = [ga * m.eq[0][band], gb * m.eq[1][band]].map(|v| v * v);
    (g, (t >= p.out_at).then_some(p.in_at + (t - p.out_at) * speed))
}

/// The model's two inputs for `p`, mel `[64, 160]` and onset flux `[4, 2580]`, from the songs' own sound: a 30 s
/// clip around the window's middle as the mix would play it.
pub fn predicted(ha: &Heard, hb: &Heard, a: &Aura, b: &Aura, p: &Plan) -> (Vec<f32>, Vec<f32>) {
    let start = p.out_at + p.bars * a.bar / 2.0 - CLIP / 2.0;
    let sp = speed(a, b);
    fn at<T>(v: &[T], s: f64, hop: usize) -> Option<&T> {
        usize::try_from((s * SR / hop as f64).round() as i64).ok().and_then(|i| v.get(i))
    }
    let centre: Vec<usize> = (0..MELS)
        .map(|i| {
            let m = |h: f64| 2595.0 * (1.0 + h / 700.0).log10();
            let inv = |x: f64| 700.0 * (10f64.powf(x / 2595.0) - 1.0);
            eq_band(inv(m(30.0) + (m(5400.0) - m(30.0)) * (i + 1) as f64 / (MELS + 1) as f64))
        })
        .collect();
    let frames = POOL * FRAMES + 2;
    let mut db = vec![[0f32; MELS]; frames];
    for (i, row) in db.iter_mut().enumerate() {
        let t = start + (i * HOP) as f64 / SR;
        for (k, o) in row.iter_mut().enumerate() {
            let (g, tb) = gains(a, p, t, centre[k], sp);
            let pa = at(&ha.mel, t, HOP).map_or(0.0, |r| r[k]);
            let pb = tb.and_then(|s| at(&hb.mel, s, HOP)).map_or(0.0, |r| r[k]);
            *o = 10.0 * (g[0] * pa + g[1] * pb + 1e-8).log10();
        }
    }
    let mut mel = vec![0f32; MELS * FRAMES];
    for f in 0..FRAMES {
        for k in 0..MELS {
            mel[k * FRAMES + f] = (0..POOL).map(|j| db[f * POOL + j][k]).sum::<f32>() / POOL as f32;
        }
    }
    let mean = mel.iter().sum::<f32>() / mel.len() as f32;
    mel.iter_mut().for_each(|v| *v -= mean);
    let fine_eq = [0, 1, 1, 2];
    let mut flux = vec![0f32; 4 * FINE];
    let mut last = [None::<f32>; 4];
    for i in 0..FINE {
        let t = start + (i * FINE_HOP) as f64 / SR;
        for k in 0..4 {
            let (g, tb) = gains(a, p, t, fine_eq[k], sp);
            let pa = at(&ha.fine, t, FINE_HOP).map_or(0.0, |r| r[k]);
            let pb = tb.and_then(|s| at(&hb.fine, s, FINE_HOP)).map_or(0.0, |r| r[k]);
            let e = 10.0 * (g[0] * pa + g[1] * pb + 1e-8).log10();
            flux[k * FINE + i] = last[k].map_or(0.0, |l| (e - l).max(0.0));
            last[k] = Some(e);
        }
    }
    (mel, flux)
}

fn dir() -> Option<PathBuf> {
    Some(djsugar_engine::cache::models_dir()?.join("flow"))
}

const URL: &str = "https://github.com/winnerspiros/djsugar/releases/download/npu";

/// Fetches `name` once on its own thread when it is not on hand (tried at most daily); without it Flow ranks as
/// before.
pub(super) fn fetch(name: &'static str) {
    let Some(dir) = dir() else { return };
    let file = dir.join(format!("{name}.rten"));
    let tried = dir.join(format!("{name}.tried"));
    let recent = std::fs::metadata(&tried).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if cfg!(test) || file.exists() || recent.is_some_and(|e| e.as_secs() < 86_400) {
        return;
    }
    let _ = std::thread::Builder::new().name(format!("{name}-fetch")).spawn(move || {
        djsugar_engine::background::lower_priority();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&tried, b"");
        let part = dir.join(format!("{name}.rten.part"));
        let url = format!("{URL}/{name}.onnx");
        match sugar_net::http::download(&url, &[], &part, None, 1, &|_, _| true) {
            Ok(_) => {
                let _ = std::fs::rename(&part, &file);
                crate::log::note(&format!("flow: {name} fetched"));
            }
            Err(_) => {
                let _ = std::fs::remove_file(&part);
            }
        }
    });
}

type Opened = (Box<dyn djsugar_infer::Session>, &'static str);

/// Opens `name` from `dir` and checks it scores a silent clip: its number of scores.
fn open(dir: &std::path::Path, name: &'static str) -> Result<Box<dyn djsugar_infer::Session>, String> {
    let spec = djsugar_infer::Spec { name: name.into(), inputs: vec![vec![1, MELS, FRAMES], vec![1, 4, FINE]] };
    let s = djsugar_infer::Backend::open(&djsugar_infer::rten::Rten, &spec, dir).map_err(|e| e.to_string())?;
    let out = s
        .run(&[(&[1, MELS, FRAMES], &[0.0; MELS * FRAMES]), (&[1, 4, FINE], &vec![0.0; 4 * FINE])])
        .map_err(|e| e.to_string())?;
    let fine = out.first().is_some_and(|o| !o.is_empty() && o.iter().all(|v| v.is_finite()));
    if fine { Ok(s) } else { Err(format!("{name} gave no score")) }
}

/// The judge, else the critic, on the CPU (rten), opened once one is on hand; asked again after a fetch lands.
fn session() -> Option<&'static Opened> {
    static OPENED: OnceLock<Opened> = OnceLock::new();
    static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
    if let Some(s) = OPENED.get() {
        return Some(s);
    }
    {
        let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
        if asked.is_some_and(|t| t.elapsed() < Duration::from_secs(600)) {
            return None;
        }
        *asked = Some(Instant::now());
    }
    fetch(JUDGE);
    fetch(NAME);
    let dir = dir()?;
    for name in [JUDGE, NAME] {
        if !dir.join(format!("{name}.rten")).exists() {
            continue;
        }
        match open(&dir, name) {
            Ok(s) => return Some(OPENED.get_or_init(|| (s, name))),
            Err(e) => crate::log::note(&format!("flow: {name} would not open: {e}")),
        }
    }
    None
}

/// Members' scores folded: their mean, counted half where they disagree by more than [`SPLIT`].
pub fn fold(scores: &[f32]) -> Option<f32> {
    let n = scores.len() as f32;
    if scores.is_empty() || scores.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mean = scores.iter().sum::<f32>() / n;
    let (lo, hi) = scores.iter().fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
    Some(if hi - lo > SPLIT { 0.5 + (mean - 0.5) * 0.5 } else { mean })
}

/// The critic's score for `p`, None without the model.
pub fn score(ha: &Heard, hb: &Heard, a: &Aura, b: &Aura, p: &Plan) -> Option<f32> {
    let s = session()?;
    let (mel, flux) = predicted(ha, hb, a, b, p);
    let out = s.0.run(&[(&[1, MELS, FRAMES], &mel), (&[1, 4, FINE], &flux)]).ok()?;
    fold(out.first()?)
}

/// The critic's say on a live edit of song `a` from `at` to `to` (seconds), over the same moment played
/// straight: above 0 when the jump sounds as a DJ's would.
pub fn edit(h: &Heard, a: &Aura, at: f64, to: f64) -> Option<f32> {
    if h.mel.is_empty() {
        return None;
    }
    let jump = super::edit_plan(a, at, to);
    let straight = super::edit_plan(a, at, at);
    Some(score(h, h, a, a, &jump)? - score(h, h, a, a, &straight)?)
}

/// The critic's say on a stem moment of song `a` (only `kept` stems heard from `at` for `bars`), mixed from the
/// stems by their gains over a clip around it, over the same clip played whole. A combo's `layers` program is
/// heard with it by its fader, EQ and filter curves (its effects' own sound is not rendered).
pub fn stem_moment(
    h: &Heard,
    audio: &djsugar_engine::Audio,
    a: &Aura,
    at: f64,
    bars: f64,
    kept: &[usize],
    layers: Option<&Plan>,
) -> Option<f32> {
    let stems = audio.stems()?;
    let (rate, len) = (f64::from(audio.sample_rate), audio.len());
    let end = at + bars * a.bar;
    let mid = (at + end) / 2.0;
    let names: Vec<String> = stems.info.iter().map(|s| s.name.clone()).collect();
    let index = |n: &str, i: usize| names.iter().position(|m| m == n).unwrap_or(i);
    let mut only = [0.0; djsugar_engine::stems::MAX_STEMS];
    for (i, n) in ["drums", "bass", "other", "vocals"].iter().enumerate() {
        if kept.contains(&i)
            && let Some(g) = only.get_mut(index(n, i))
        {
            *g = 1.0;
        }
    }
    let all = [1.0; djsugar_engine::stems::MAX_STEMS];
    // Starts on a hop, so the padded frames below line up with the song's own.
    let first = ((mid - CLIP / 2.0 - 1.0).max(0.0) * SR / HOP as f64).floor() as usize;
    let count = ((CLIP + 2.0) * SR) as usize;
    if stems.decoded() < (((first * HOP) as f64 + count as f64) / SR * rate) as usize {
        return None;
    }
    let x: Vec<f32> = (0..count)
        .map(|i| {
            let t = (first * HOP + i) as f64 / SR;
            let j = ((t * rate) as usize).min(len.saturating_sub(1));
            let g = if (at..end).contains(&t) { &only } else { &all };
            let f = stems.mix(j, g, || audio.frame(j));
            (f[0] + f[1]) * 0.5
        })
        .collect();
    let mut heard = Heard::read(&x);
    heard.mel.splice(0..0, std::iter::repeat_n([0.0; MELS], first));
    heard.fine.splice(0..0, std::iter::repeat_n([0.0; 4], first * HOP / FINE_HOP));
    let straight = super::edit_plan(a, mid - a.bar / 2.0, mid - a.bar / 2.0);
    let played = layers.map_or(straight, |p| Plan { out_at: at, in_at: at, ..*p });
    Some(score(&heard, &heard, a, a, &played)? - score(h, h, a, a, &straight)?)
}

/// Adds the critic's say to the best few of `scored` (sorted best first) while time allows, then sorts again.
pub fn rerank<T>(heard: [&Heard; 2], a: &Aura, b: &Aura, scored: &mut [(f32, Plan, T)]) {
    if heard.iter().any(|h| h.mel.is_empty()) {
        return;
    }
    let judged = session().is_some_and(|s| s.1 == JUDGE);
    let (top, budget) = if judged { (JUDGE_TOP, JUDGE_BUDGET) } else { (TOP, BUDGET) };
    let began = Instant::now();
    let mut said = Vec::new();
    for s in scored.iter_mut().take(top) {
        if began.elapsed() > budget {
            break;
        }
        let Some(v) = score(heard[0], heard[1], a, b, &s.1) else { return };
        s.0 += SHARE * v;
        said.push(format!("{v:.2}"));
    }
    if !said.is_empty() {
        scored.sort_by(|x, y| y.0.total_cmp(&x.0));
        crate::log::note(&format!("flow: the critic heard {} in {} ms", said.join(" "), began.elapsed().as_millis()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_that_disagree_count_half() {
        assert!((fold(&[0.9, 0.8, 0.85]).unwrap() - 0.85).abs() < 1e-6);
        assert!((fold(&[0.9, 0.3, 0.9]).unwrap() - 0.6).abs() < 1e-6);
        assert_eq!(fold(&[0.7]), Some(0.7));
        assert_eq!(fold(&[]), None);
    }

    #[test]
    fn the_mixed_clip_has_the_models_shape_and_only_a_before_the_window() {
        let x: Vec<f32> = (0..(SR as usize * 90)).map(|i| ((i as f64 * 0.05).sin() * 0.3) as f32).collect();
        let h = Heard::read(&x);
        assert_eq!(h.mel.len(), 1 + (x.len() - N) / HOP);
        let silent = Heard { mel: vec![[0.0; MELS]; h.mel.len()], fine: vec![[0.0; 4]; h.fine.len()] };
        let aura = Aura {
            bpm: 120.0,
            grid: true,
            confidence: 0.9,
            key: None,
            bar: 2.0,
            meter: 4,
            first: 0.0,
            length: 90.0,
            bars: vec![super::super::Bar::default(); 45],
            phrases: Vec::new(),
            lufs: None,
            intro: super::super::Edge::Beat,
            outro: super::super::Edge::Beat,
            genre: None,
            stems: false,
        };
        let plan = Plan {
            out_at: 40.0,
            in_at: 0.0,
            bars: 8.0,
            ..super::super::shape(&aura, &aura, super::super::Kind::Fade, &mut 1)
        };
        let (mel, flux) = predicted(&h, &silent, &aura, &aura, &plan);
        assert_eq!((mel.len(), flux.len()), (MELS * FRAMES, 4 * FINE));
        assert!(mel.iter().chain(&flux).all(|v| v.is_finite()));
        let (fa, fb) = (fader(0.0), fader(1.0));
        assert!((fa[0] - 1.0).abs() < 1e-6 && fa[1].abs() < 1e-6 && fb[0].abs() < 1e-6);
        assert_eq!(speed(&Aura { bpm: 170.0, ..aura.clone() }, &aura), 170.0 / 120.0);
        assert_eq!(speed(&aura, &Aura { bpm: 60.0, ..aura.clone() }), 1.0);
    }
}
