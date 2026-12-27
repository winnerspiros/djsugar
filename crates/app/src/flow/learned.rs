//! Where a DJ would leave A and enter B, from the transition planner learned on real mixes
//! (`flow_planner`, docs/flow/AI_DJ.md): a log share per bar of each song, added to a plan's score.

use super::Aura;
use super::structure::{Label, Structure};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

const NAME: &str = "flow_planner";
/// Bars the model reads; later bars are not weighed.
pub const BARS: usize = 320;
const FEATS: usize = 18;
const GENRES: [&str; 10] = [
    "techno",
    "trance",
    "drum",
    "tech house",
    "mainstage",
    "deep house",
    "house",
    "progressive",
    "melodic",
    "electronica",
];
const CTX: usize = GENRES.len() + 4;
/// The lowest log share a bar is given, so one unlikely bar never sinks a plan alone.
const FLOOR: f32 = -8.0;

fn group(l: Label) -> usize {
    match l {
        Label::Intro => 0,
        Label::Build | Label::PreChorus => 1,
        Label::Drop | Label::Chorus => 2,
        Label::Break => 3,
        Label::Outro => 5,
        Label::Verse | Label::Bridge => 7,
    }
}

/// The model's inputs for one song: bar rows, the mask of real bars and the context.
pub fn inputs(au: &Aura, s: Option<&Structure>, entry: bool) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let n = au.bars.len().min(BARS);
    let mut x = vec![0.0; BARS * FEATS];
    let mut mask = vec![0.0; BARS];
    let secs = s.map_or(&[][..], |s| &s.sections[..]);
    for b in 0..n {
        let r = &mut x[b * FEATS..(b + 1) * FEATS];
        if let Some(sec) = secs.iter().find(|x| x.from <= b && b < x.to) {
            r[group(sec.label)] = 1.0;
            r[8] = (b - sec.from).min(64) as f32 / 32.0;
            r[9] = (sec.to - b).min(64) as f32 / 32.0;
            r[10] = f32::from(b == sec.from);
        }
        r[11] = b as f32 / n as f32;
        r[12] = (n - b) as f32 / 64.0;
        r[13] = f32::from(b % 8 == 0);
        r[14] = f32::from(b % 16 == 0);
        r[15] = f32::from(b % 32 == 0);
        r[16] = au.bpm as f32 / 200.0;
        r[17] = (au.first + b as f64 * au.bar) as f32 / 600.0;
        mask[b] = 1.0;
    }
    let mut c = vec![0.0; CTX];
    let g = au.genre.as_deref().unwrap_or("").to_lowercase();
    let at = GENRES.iter().position(|k| g.contains(k)).unwrap_or(GENRES.len());
    c[at] = 1.0;
    c[CTX - 3] = f32::from(entry);
    c[CTX - 2] = 0.1;
    c[CTX - 1] = au.bpm as f32 / 200.0;
    (x, mask, c)
}

/// Log shares over the song's bars from raw scores, floored at [`FLOOR`].
pub fn log_shares(raw: &[f32], n: usize) -> Vec<f32> {
    let v = &raw[..n.min(raw.len())];
    let top = v.iter().copied().fold(f32::MIN, f32::max);
    let sum: f32 = v.iter().map(|x| (x - top).exp()).sum();
    v.iter().map(|x| (x - top - sum.ln()).max(FLOOR)).collect()
}

fn dir() -> Option<PathBuf> {
    Some(djsugar_engine::cache::models_dir()?.join("flow"))
}

fn session() -> Option<&'static dyn djsugar_infer::Session> {
    static OPENED: OnceLock<Box<dyn djsugar_infer::Session>> = OnceLock::new();
    static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
    if let Some(s) = OPENED.get() {
        return Some(s.as_ref());
    }
    {
        let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
        if asked.is_some_and(|t| t.elapsed() < Duration::from_secs(600)) {
            return None;
        }
        *asked = Some(Instant::now());
    }
    super::critic::fetch(NAME);
    let dir = dir()?;
    if !dir.join(format!("{NAME}.rten")).exists() {
        return None;
    }
    let spec =
        djsugar_infer::Spec { name: NAME.into(), inputs: vec![vec![1, BARS, FEATS], vec![1, BARS], vec![1, CTX]] };
    match djsugar_infer::Backend::open(&djsugar_infer::rten::Rten, &spec, &dir) {
        Ok(s) => Some(OPENED.get_or_init(|| s).as_ref()),
        Err(e) => {
            crate::log::note(&format!("flow: {NAME} would not open: {e}"));
            None
        }
    }
}

/// Log shares per bar of where a DJ leaves (`entry` false) or enters the song; None without the model.
pub fn points(au: &Aura, s: Option<&Structure>, entry: bool) -> Option<Vec<f32>> {
    let n = au.bars.len().min(BARS);
    if n < 16 {
        return None;
    }
    let s0 = session()?;
    let (x, m, c) = inputs(au, s, entry);
    let out = s0.run(&[(&[1, BARS, FEATS], &x), (&[1, BARS], &m), (&[1, CTX], &c)]).ok()?;
    let raw = out.first()?;
    raw.iter().all(|v| v.is_finite()).then(|| log_shares(raw, n))
}

/// The share at `t` seconds of the song against an even one, 0 where unknown: raw log shares of ~80 bars sat
/// near -4.4 each, so every plan's score read negative.
pub fn at(au: &Aura, shares: Option<&[f32]>, t: f64) -> f32 {
    let Some(v) = shares else { return 0.0 };
    let b = ((t - au.first) / au.bar.max(1e-3)).floor();
    let even = (v.len().max(1) as f32).ln();
    if b < 0.0 { 0.0 } else { v.get(b as usize).copied().unwrap_or(FLOOR) + even }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_sum_to_one_and_are_floored() {
        let v = log_shares(&[0.0, 1.0, 2.0, -100.0], 4);
        let sum: f32 = v[..3].iter().map(|x| x.exp()).sum();
        assert!(sum > 0.99 && sum <= 1.0 + 1e-4);
        assert_eq!(v[3], FLOOR);
    }

    /// The log's 'top: long blend 8b -0.86': an even bar over 80 adds nothing, a likelier one adds.
    #[test]
    fn an_even_share_scores_nothing() {
        let au = Aura { bar: 2.0, ..super::super::timing::tests::bare(160.0) };
        let even = log_shares(&[0.0; 80], 80);
        assert!(at(&au, Some(&even), 10.0).abs() < 1e-4);
        let mut raw = [0.0; 80];
        raw[5] = 2.0;
        assert!(at(&au, Some(&log_shares(&raw, 80)), 10.5) > 0.5);
    }
}
