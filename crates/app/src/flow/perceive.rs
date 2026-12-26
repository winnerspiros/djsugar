//! How Flow perceives each song: features read from its analysis (tempo, grid, key, energy curve, voices, tone),
//! what the catalogues call it ([`super::meta`]), and an embedding of its sound from a music model on the NPU
//! or the CPU. All of it found once a song, on one worker thread, kept for [`profile`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::meta::{self, Meta, Tag};
use super::{Aura, Bar};

/// Bars an energy curve's point stands for: a phrase.
const CURVE_BARS: usize = 8;

/// What the analysis says of a song, each share 0 to 1.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Features {
    pub bpm: f64,
    /// How steady the beat is on its grid; 0 without a grid.
    pub grid: f32,
    /// As a DJ writes it, "F#m", and its Camelot number; None where no key was found.
    pub key: Option<(String, u8)>,
    /// Each phrase's mean level, in order.
    pub energy: Vec<f32>,
    pub energy_mean: f32,
    /// How much the level moves from phrase to phrase (its spread).
    pub dynamics: f32,
    /// The share of bars with singing heard (from the vocal stem where separated).
    pub vocal: f32,
    /// The tone: mean and spread of the low and high bands' shares.
    pub bass: (f32, f32),
    pub bright: (f32, f32),
    pub lufs: Option<f32>,
}

fn spread(xs: impl Iterator<Item = f32> + Clone) -> (f32, f32) {
    let n = xs.clone().count().max(1) as f32;
    let mean = xs.clone().sum::<f32>() / n;
    (mean, (xs.map(|x| (x - mean).powi(2)).sum::<f32>() / n).sqrt())
}

/// The features of a song from its aura.
pub fn features(a: &Aura) -> Features {
    let energy: Vec<f32> =
        a.bars.chunks(CURVE_BARS).map(|c| c.iter().map(|b| b.energy).sum::<f32>() / c.len() as f32).collect();
    let (energy_mean, dynamics) = spread(energy.iter().copied());
    let n = a.bars.len().max(1) as f32;
    let band = |f: fn(&Bar) -> f32| spread(a.bars.iter().map(f));
    Features {
        bpm: a.bpm,
        grid: if a.grid { a.confidence } else { 0.0 },
        key: a.key.map(|k| (k.name(), k.camelot_number())),
        energy,
        energy_mean,
        dynamics,
        vocal: a.bars.iter().filter(|b| b.vocal > 0.5).count() as f32 / n,
        bass: band(|b| b.bass),
        bright: band(|b| b.bright),
        lufs: a.lufs,
    }
}

/// The music models an embedding comes from, each in its own slot: CLAP's is commercial-OK and published with
/// the app's parts; EffNet-Discogs is non-commercial, so used only where the listener downloaded it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Clap,
    EffNetDiscogs,
}

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Model::Clap => "clap_audio",
            Model::EffNetDiscogs => "effnet_discogs",
        }
    }

    /// The sample rate and seconds of one window the model takes, as mono samples (its mel front is in it).
    fn window(self) -> (u32, usize) {
        match self {
            Model::Clap => (48_000, 10),
            Model::EffNetDiscogs => (16_000, 10),
        }
    }
}

/// An embedding: unit length, so neighbours are by dot product.
#[derive(Clone, Debug, PartialEq)]
pub struct Embedding {
    pub model: Model,
    pub values: Box<[f32]>,
}

/// Everything Flow knows of a song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub features: Features,
    pub meta: Option<Meta>,
    pub embedding: Option<Embedding>,
}

impl Profile {
    /// Its genre and style tags, most believed first; empty until the catalogues answered.
    pub fn tags(&self) -> &[Tag] {
        self.meta.as_ref().map_or(&[], |m| m.tags.as_slice())
    }

    /// One line for the log.
    pub fn describe(&self) -> String {
        let f = &self.features;
        let mut s = format!("{:.1} bpm (grid {:.2})", f.bpm, f.grid);
        if let Some((k, c)) = &f.key {
            s += &format!(", {k} ({c})");
        }
        s += &format!(
            ", energy {:.2}±{:.2} over {} phrases, voice {:.0}%, bass {:.2}±{:.2}, bright {:.2}±{:.2}",
            f.energy_mean,
            f.dynamics,
            f.energy.len(),
            f.vocal * 100.0,
            f.bass.0,
            f.bass.1,
            f.bright.0,
            f.bright.1
        );
        if let Some(l) = f.lufs {
            s += &format!(", {l:.1} LUFS");
        }
        if let Some(m) = &self.meta {
            s += &format!(", isrc {} year {} country {}", m.isrc, m.year, m.country);
            if m.bpm > 0.0 || !m.key.is_empty() {
                s += &format!(", catalogue {:.1} bpm {}", m.bpm, m.key);
            }
        }
        for t in self.tags().iter().take(4) {
            let from: Vec<&str> = t.sources.iter().map(|s| s.name()).collect();
            s += &format!(", {} {:.2} ({})", t.name, t.confidence, from.join("+"));
        }
        if let Some(e) = &self.embedding {
            s += &format!(", {} embedding of {}", e.model.name(), e.values.len());
        }
        s
    }
}

/// What the worker is asked for one song.
struct Job {
    key: String,
    ask: meta::Ask,
    path: Option<PathBuf>,
}

enum Came {
    Meta(String, Meta),
    Embedding(String, Embedding),
}

/// Every song's profile, by the library's key.
#[derive(Default)]
pub struct Profiles {
    known: HashMap<String, Profile>,
    worker: Option<(Sender<Job>, Receiver<Came>)>,
}

/// The profile of `song` (the library's key), as far as it is known.
pub fn profile<'a>(s: &'a crate::state::State, song: &str) -> Option<&'a Profile> {
    s.profiles.known.get(song)
}

impl Profiles {
    /// Starts on a song once: its features now, the catalogues and the embedding on the worker.
    pub fn ask(&mut self, key: &str, ask: meta::Ask, path: Option<&Path>, aura: &Aura) {
        self.take();
        if self.known.contains_key(key) {
            return;
        }
        self.known.insert(key.to_owned(), Profile { features: features(aura), ..Profile::default() });
        let (jobs, _) = self.worker.get_or_insert_with(start);
        let _ = jobs.send(Job { key: key.to_owned(), ask, path: path.map(Path::to_path_buf) });
    }

    /// Files what the worker found.
    pub fn take(&mut self) {
        let Some((_, came)) = &self.worker else { return };
        for c in came.try_iter() {
            match c {
                Came::Meta(k, m) => self.known.entry(k).or_default().meta = Some(m),
                Came::Embedding(k, e) => self.known.entry(k).or_default().embedding = Some(e),
            }
        }
    }
}

/// Where the kept TIDAL sign-in is, set where the app keeps its accounts.
static TIDAL: OnceLock<PathBuf> = OnceLock::new();

pub fn tidal_kept_in(file: &Path) {
    let _ = TIDAL.set(file.to_path_buf());
}

fn start() -> (Sender<Job>, Receiver<Came>) {
    let (jobs, rx) = channel::<Job>();
    let (tx, came) = channel();
    let _ = std::thread::Builder::new().name("perceive".into()).spawn(move || {
        let dir = crate::store::dir().map(|d| d.join("flow-meta"));
        for j in rx {
            if let Some(dir) = &dir {
                let kept = TIDAL.get().and_then(|f| std::fs::read_to_string(f).ok());
                let m = meta::fetch(&j.ask, dir, kept.as_deref());
                if tx.send(Came::Meta(j.key.clone(), m)).is_err() {
                    return;
                }
            }
            if let Some(e) = j.path.as_deref().and_then(embed_file) {
                let _ = tx.send(Came::Embedding(j.key, e));
            }
        }
    });
    (jobs, came)
}

type Opened = (Model, Arc<dyn djsugar_infer::Session>);

/// The embedding model opened, once: the downloaded EffNet slot first, else CLAP; None where neither is on hand.
fn session() -> Option<&'static Opened> {
    static OPENED: Mutex<Option<Option<&'static Opened>>> = Mutex::new(None);
    let mut opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
    *opened.get_or_insert_with(|| {
        let models = djsugar_engine::cache::models_dir()?;
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&models)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("npu-v")))
            .collect();
        dirs.push(models.join("embed"));
        let backends = djsugar_infer::backends();
        for model in [Model::EffNetDiscogs, Model::Clap] {
            let (rate, secs) = model.window();
            let shape = vec![1, rate as usize * secs];
            let spec = djsugar_infer::Spec { name: model.name().into(), inputs: vec![shape.clone()] };
            let check = |s: &dyn djsugar_infer::Session| {
                let out = s.run(&[(&shape[..], &vec![0.0; shape[1]][..])])?;
                let fine = out.first().is_some_and(|o| !o.is_empty() && o.iter().all(|v| v.is_finite()));
                if fine { Ok(()) } else { Err(String::from("no embedding")) }
            };
            for dir in &dirs {
                let any = backends.iter().any(|b| dir.join(b.kind().file(model.name())).exists());
                if !any {
                    continue;
                }
                match djsugar_infer::open(&spec, dir, &backends, None, &check) {
                    Ok(o) => {
                        crate::log::note(&format!("flow: {} embeddings on {}", model.name(), o.session.kind().name()));
                        return Some(&*Box::leak(Box::new((model, Arc::from(o.session)))));
                    }
                    Err(e) => crate::log::note(&format!("flow: {} would not open: {e}", model.name())),
                }
            }
        }
        None
    })
}

/// Mono at `rate`, linearly resampled.
fn mono(frames: &[[f32; 2]], from: u32, rate: u32) -> Vec<f32> {
    let step = f64::from(from) / f64::from(rate);
    let n = (frames.len() as f64 / step) as usize;
    (0..n)
        .map(|i| {
            let at = i as f64 * step;
            let (j, t) = (at as usize, at.fract() as f32);
            let s = |k: usize| frames.get(k).map_or(0.0, |f| (f[0] + f[1]) * 0.5);
            s(j) * (1.0 - t) + s(j + 1) * t
        })
        .collect()
}

/// The windows an embedding is the mean of: a song's quarter, half and three quarters.
fn windows(len: usize, size: usize) -> Vec<usize> {
    if len <= size {
        return vec![0];
    }
    [0.25, 0.5, 0.75].iter().map(|f| ((len as f64 * f) as usize).saturating_sub(size / 2).min(len - size)).collect()
}

fn unit(mut v: Vec<f32>) -> Box<[f32]> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter_mut().for_each(|x| *x /= n);
    v.into_boxed_slice()
}

fn embed_file(path: &Path) -> Option<Embedding> {
    let (model, s) = session()?;
    let track = sugar_decode::file(path).ok()?;
    let (rate, secs) = model.window();
    let size = rate as usize * secs;
    let wave = mono(&track.frames, track.rate, rate);
    let mut sum: Vec<f32> = Vec::new();
    for at in windows(wave.len(), size) {
        let mut w = wave[at..(at + size).min(wave.len())].to_vec();
        w.resize(size, 0.0);
        let out = s.run(&[(&[1, size][..], &w[..])]).ok()?.into_iter().next()?;
        sum.resize(out.len(), 0.0);
        sum.iter_mut().zip(&out).for_each(|(a, b)| *a += b);
    }
    Some(Embedding { model: *model, values: unit(sum) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn features_from_bars() {
        let bar = |e: f32, v: f32| Bar { energy: e, bass: 0.4, bright: 0.2, vocal: v };
        let mut bars = vec![bar(0.2, 0.0); 8];
        bars.extend(vec![bar(0.8, 0.9); 8]);
        let a = Aura {
            bpm: 124.0,
            grid: true,
            confidence: 0.9,
            key: None,
            bar: 2.0,
            meter: 4,
            first: 0.0,
            length: 32.0,
            bars,
            phrases: Vec::new(),
            lufs: Some(-9.0),
            intro: super::super::Edge::Beat,
            outro: super::super::Edge::Beat,
            genre: None,
            stems: false,
        };
        let f = features(&a);
        assert_eq!(f.energy.len(), 2);
        assert!((f.energy_mean - 0.5).abs() < 1e-5 && (f.dynamics - 0.3).abs() < 1e-5);
        assert!((f.vocal - 0.5).abs() < 1e-6 && f.bass.1 < 1e-6);
        assert!(Profile { features: f, ..Profile::default() }.describe().starts_with("124.0 bpm"));
    }

    #[test]
    fn windows_and_resampling() {
        assert_eq!(windows(100, 200), [0]);
        assert_eq!(windows(1000, 100), [200, 450, 700]);
        assert_eq!(mono(&[[1.0, 0.0]; 96], 96_000, 48_000).len(), 48);
        let u = unit(vec![3.0, 4.0]);
        assert!((u[0] - 0.6).abs() < 1e-6);
    }
}
