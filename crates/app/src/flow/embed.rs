//! DJ Sugar's own song embedding (`flow_embed.onnx`, odj's embed/scripts/train.py): 64 numbers for a song's sound,
//! learned from which songs DJs played next to each other and which share a playlist; near means fits after. Takes
//! the critic's mel frames in dB, three 10 s windows a song; an optional `npu` release download (docs/flow.md).

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use super::critic::{Heard, MELS};

pub const NAME: &str = "flow_embed";
/// The embedding's length.
pub const DIM: usize = 64;
/// Frames of one window (10.2 s).
pub const FRAMES: usize = 216;
/// Samples at 11025 Hz one window is read from.
pub const CLIP: usize = 2048 + (FRAMES - 1) * 512;

/// Cosine of random pairs of songs at 0, 5, ..., 100 percent, measured on the training script's songs.
/// [`fit`] reads a pair's cosine against it.
const RANDOM_COS: [f32; 21] = [
    -1.0, 0.1244, 0.1871, 0.2312, 0.2682, 0.2996, 0.329, 0.3563, 0.3821, 0.4074, 0.4323, 0.4575, 0.4826, 0.5088,
    0.5359, 0.5641, 0.5949, 0.629, 0.6703, 0.7265, 1.0,
];

fn dir() -> Option<PathBuf> {
    Some(djsugar_engine::cache::models_dir()?.join("flow"))
}

const URL: &str = "https://github.com/winnerspiros/djsugar/releases/download/npu";

/// Fetches the model once on a thread of its own, at most daily while the release has none.
fn fetch() {
    let Some(dir) = dir() else { return };
    let file = dir.join(format!("{NAME}.rten"));
    let tried = dir.join(format!("{NAME}.tried"));
    let recent = std::fs::metadata(&tried).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if cfg!(test) || file.exists() || recent.is_some_and(|e| e.as_secs() < 86_400) {
        return;
    }
    let _ = std::thread::Builder::new().name("flow-embed-fetch".into()).spawn(move || {
        djsugar_engine::background::lower_priority();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&tried, b"");
        let part = dir.join(format!("{NAME}.rten.part"));
        match sugar_net::http::download(&format!("{URL}/{NAME}.onnx"), &[], &part, None, 1, &|_, _| true) {
            Ok(_) => {
                let _ = std::fs::rename(&part, &file);
                crate::log::note(&format!("flow: {NAME} fetched"));
            }
            Err(_) => {
                let _ = std::fs::remove_file(&part);
            }
        }
    });
}

/// Opens the model in `dir` and checks it embeds a silent window.
pub fn open(dir: &std::path::Path) -> Result<Box<dyn djsugar_infer::Session>, String> {
    let spec = djsugar_infer::Spec { name: NAME.into(), inputs: vec![vec![1, MELS, FRAMES]] };
    let s = djsugar_infer::Backend::open(&djsugar_infer::rten::Rten, &spec, dir).map_err(|e| e.to_string())?;
    let out = s.run(&[(&[1, MELS, FRAMES], &[-100.0; MELS * FRAMES])]).map_err(|e| e.to_string())?;
    let fine = out.first().is_some_and(|o| o.len() == DIM && o.iter().all(|v| v.is_finite()));
    if fine { Ok(s) } else { Err(format!("{NAME} gave no embedding")) }
}

/// The model, opened once it is on hand; asked again ten minutes after a miss.
fn session() -> Option<&'static dyn djsugar_infer::Session> {
    static OPENED: OnceLock<Box<dyn djsugar_infer::Session>> = OnceLock::new();
    static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
    if let Some(s) = OPENED.get() {
        return Some(&**s);
    }
    {
        let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
        if asked.is_some_and(|t| t.elapsed() < Duration::from_secs(600)) {
            return None;
        }
        *asked = Some(Instant::now());
    }
    fetch();
    let dir = dir()?;
    if !dir.join(format!("{NAME}.rten")).exists() {
        return None;
    }
    match open(&dir) {
        Ok(s) => Some(&**OPENED.get_or_init(|| s)),
        Err(e) => {
            crate::log::note(&format!("flow: {NAME} would not open: {e}"));
            None
        }
    }
}

/// Whether the model is on hand (fetching it if not).
pub fn ready() -> bool {
    session().is_some()
}

/// The first frame of each window for a song of `len` frames: a quarter, half and three quarters in.
pub fn windows(len: usize) -> Vec<usize> {
    if len <= FRAMES {
        return vec![0];
    }
    [0.25, 0.5, 0.75].iter().map(|f| ((len as f64 * f) as usize).saturating_sub(FRAMES / 2).min(len - FRAMES)).collect()
}

/// One window of linear mel frames as the model takes it: dB, band-major (`[MELS][FRAMES]`), short ones padded
/// with silence.
pub fn window_db(frames: &[[f32; MELS]]) -> Vec<f32> {
    let mut x = vec![-100.0f32; MELS * FRAMES];
    for (t, f) in frames.iter().take(FRAMES).enumerate() {
        for (m, &p) in f.iter().enumerate() {
            x[m * FRAMES + t] = (10.0 * (f64::from(p) + 1e-10).log10()) as f32;
        }
    }
    x
}

fn unit(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter_mut().for_each(|x| *x /= n);
}

/// A song's embedding from its linear mel frames (the critic's), with `s`.
pub fn embed_frames_with(s: &dyn djsugar_infer::Session, mel: &[[f32; MELS]]) -> Option<[f32; DIM]> {
    if mel.is_empty() {
        return None;
    }
    let mut sum = [0f32; DIM];
    for at in windows(mel.len()) {
        let x = window_db(&mel[at..]);
        let out = s.run(&[(&[1, MELS, FRAMES], &x)]).ok()?.into_iter().next()?;
        if out.len() != DIM || !out.iter().all(|v| v.is_finite()) {
            return None;
        }
        sum.iter_mut().zip(&out).for_each(|(a, b)| *a += b);
    }
    unit(&mut sum);
    Some(sum)
}

/// A song's embedding from what the critic heard of it; None without the model.
pub fn embed(heard: &Heard) -> Option<[f32; DIM]> {
    embed_frames_with(session()?, heard.mel())
}

/// A song's embedding from its whole sound, mono at 11025 Hz; None without the model.
pub fn embed_mono(x: &[f32]) -> Option<[f32; DIM]> {
    let s = session()?;
    // Only the three windows are read, not the whole song.
    let hop = 512;
    let frames = if x.len() < 2048 { 0 } else { 1 + (x.len() - 2048) / hop };
    let mut mel = vec![[0f32; MELS]; frames];
    for at in windows(frames) {
        let from = at * hop;
        let to = (from + CLIP).min(x.len());
        let h = Heard::read(&x[from..to]);
        for (i, f) in h.mel().iter().enumerate().take(FRAMES) {
            if let Some(slot) = mel.get_mut(at + i) {
                *slot = *f;
            }
        }
    }
    embed_frames_with(s, &mel)
}

/// Two embeddings' cosine, -1 to 1 (both are unit length).
pub fn similarity(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(p, q)| p * q).sum()
}

/// How well `b` fits after `a`, 0 to 1: the share of random song pairs whose cosine it beats.
pub fn fit(a: &[f32], b: &[f32]) -> f32 {
    fit_on(&RANDOM_COS, a, b)
}

/// [`fit`] by `q`, the random pairs' cosines at even shares from -1 to 1 (see [`calibrate`]).
pub fn fit_on(q: &[f32], a: &[f32], b: &[f32]) -> f32 {
    let c = similarity(a, b);
    let i = q.iter().position(|&q| q >= c).unwrap_or(q.len() - 1);
    if i == 0 {
        return 0.0;
    }
    let (lo, hi) = (q[i - 1], q[i]);
    let t = if hi > lo { ((c - lo) / (hi - lo)).clamp(0.0, 1.0) } else { 1.0 };
    ((i - 1) as f32 + t) / (q.len() - 1) as f32
}

/// The cosines of pairs of `songs` (some thousands at most) at the shares [`fit`]'s table has, -1 and 1 at the
/// ends; None for fewer than eight songs.
pub fn calibrate(songs: &[&[f32]]) -> Option<Vec<f32>> {
    let n = songs.len();
    if n < 8 {
        return None;
    }
    let step = (n * (n - 1) / 2 / 4000).max(1);
    let mut cos: Vec<f32> = (0..n)
        .flat_map(|i| (i + 1..n).map(move |j| (i, j)))
        .step_by(step)
        .filter(|&(i, j)| songs[i].len() == songs[j].len())
        .map(|(i, j)| similarity(songs[i], songs[j]))
        .collect();
    if cos.len() < 8 {
        return None;
    }
    cos.sort_by(f32::total_cmp);
    let last = RANDOM_COS.len() - 1;
    let mut q: Vec<f32> = (0..=last).map(|k| cos[(k * (cos.len() - 1)) / last]).collect();
    (q[0], q[last]) = (-1.0, 1.0);
    Some(q)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_sit_at_the_quarters() {
        assert_eq!(windows(100), [0]);
        assert_eq!(windows(2000), [392, 892, 1392]);
        assert!(windows(FRAMES + 1).iter().all(|&w| w + FRAMES <= FRAMES + 1));
    }

    #[test]
    fn a_window_is_band_major_decibels() {
        let mut f = [[1e-10f32; MELS]; 3];
        f[1][2] = 1.0;
        let x = window_db(&f);
        assert_eq!(x.len(), MELS * FRAMES);
        assert!(x[2 * FRAMES + 1].abs() < 1e-3);
        assert!((x[0] + 97.0).abs() < 0.1);
        assert_eq!(x[FRAMES - 1], -100.0);
    }

    #[test]
    fn fit_is_monotone_and_bounded() {
        let a = [1.0, 0.0];
        let f = |c: f32| fit(&a, &[c, (1.0 - c * c).max(0.0).sqrt()]);
        assert_eq!(f(-1.0), 0.0);
        assert!((f(1.0) - 1.0).abs() < 1e-6);
        assert!(f(0.2) < f(0.5) && f(0.5) < f(0.9));
    }

    /// With `DJSUGAR_EMBED_DIR` holding `flow_embed.rten` and train.py's `parity.json`, the app's front end and
    /// rten give the training script's embedding of the same sweep.
    #[test]
    fn the_app_embeds_as_the_training_script_did() {
        let Some(dir) = std::env::var_os("DJSUGAR_EMBED_DIR").map(PathBuf::from) else { return };
        let s = open(&dir).expect("opens");
        let reference = std::fs::read_to_string(dir.join("parity.json")).expect("parity.json");
        let want: Vec<f32> = reference
            .split("\"embedding\": [")
            .nth(1)
            .and_then(|r| r.split(']').next())
            .expect("embedding")
            .split(',')
            .map(|v| v.trim().parse().expect("number"))
            .collect();
        let sr = 11025.0;
        let x: Vec<f32> = (0..CLIP)
            .map(|i| {
                let t = i as f64 / sr;
                (0.3 * (std::f64::consts::TAU * (110.0 + 400.0 * t) * t).sin()) as f32
            })
            .collect();
        let h = Heard::read(&x);
        let x = window_db(h.mel());
        let began = Instant::now();
        let got = s.run(&[(&[1, MELS, FRAMES], &x)]).expect("runs").remove(0);
        eprintln!("{NAME}: one window in {:.1} ms on the CPU", began.elapsed().as_secs_f64() * 1000.0);
        let worst = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(worst < 2e-3, "worst {worst}: {got:?} vs {want:?}");
    }
}
