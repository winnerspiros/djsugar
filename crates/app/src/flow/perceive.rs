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

/// How a beat grid's tempo stands against the catalogue's (TIDAL, Deezer): `Some(1.0)` agreeing within 4%,
/// `Some(2.0)` or `Some(0.5)` with the grid at double or half time, None where either is unknown or they differ
/// otherwise (a remix or live take the catalogue says nothing of).
pub fn octave_against(grid_bpm: f64, catalogue_bpm: f64) -> Option<f64> {
    if grid_bpm <= 0.0 || catalogue_bpm <= 0.0 {
        return None;
    }
    [1.0, 2.0, 0.5].into_iter().find(|k| ((grid_bpm / (catalogue_bpm * k)) - 1.0).abs() <= 0.04)
}

/// A song's catalogue tempo: its profile's once the catalogues answered (`meta_bpm`), else the one TIDAL gave
/// with its row (`said`, by the track ID its saved file `tidal<id>` is named by) from the radio or search that
/// offered it. Waiting for the profile, the first plans went on a grid read at 150 for a song of 75 (174 for
/// 87, 148.5 for 99) and drop-cut a 27% gap that was none.
pub fn catalogue_tempo(meta_bpm: f64, file: Option<&std::path::Path>, said: impl Fn(&str) -> Option<f32>) -> f64 {
    if meta_bpm > 0.0 {
        return meta_bpm;
    }
    let id = file.and_then(|f| f.file_stem()?.to_str()?.strip_prefix("tidal"));
    id.filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .and_then(said)
        .map_or(0.0, f64::from)
        .max(0.0)
}

/// The metric misreads of a beat tracker against the catalogue's tempo (grid over catalogue): 4:3 and 3:2
/// and their inverses. A grid of 123.3 for a song of 92 made a 2% pair look 31% apart.
pub fn metric_against(grid_bpm: f64, catalogue_bpm: f64) -> Option<f64> {
    if grid_bpm <= 0.0 || catalogue_bpm <= 0.0 {
        return None;
    }
    [4.0 / 3.0, 1.5, 0.75, 2.0 / 3.0].into_iter().find(|k| ((grid_bpm / (catalogue_bpm * k)) - 1.0).abs() <= 0.03)
}

/// Below this grid confidence a catalogue tempo that disagrees beyond an octave is the truer one.
pub const TRUST_GRID: f32 = 0.6;

/// The tempo a song is mixed at, its grid's against the catalogue's (TIDAL, Deezer): the catalogue's where
/// the grid reads it at 2x, 1/2, 3/2, 2/3, 4/3 or 3/4 however sure, or an unsure grid differs otherwise;
/// else the grid's. Picker and planner both: a pair picked at 140 after 140 was planned 33% apart at 93.3.
pub fn reconciled(grid_bpm: f64, sure: bool, catalogue_bpm: f64) -> f64 {
    if grid_bpm <= 0.0 || catalogue_bpm <= 0.0 || octave_against(grid_bpm, catalogue_bpm) == Some(1.0) {
        return grid_bpm;
    }
    let ratio = octave_against(grid_bpm, catalogue_bpm).or_else(|| metric_against(grid_bpm, catalogue_bpm));
    if ratio.is_some() || !sure { catalogue_bpm } else { grid_bpm }
}

/// Sets a grid's tempo to [`reconciled`], its bars re-derived from the same first downbeat; returns the grid's
/// own tempo where it changed. A 4:3 misread (133.7 for 100) made a 2% pair look 32% apart.
pub fn trust_catalogue(a: &mut super::Aura, catalogue_bpm: f64) -> Option<f64> {
    let sure = a.grid && a.confidence >= TRUST_GRID;
    let bpm = reconciled(a.bpm, sure, catalogue_bpm);
    if a.bpm <= 0.0 || (bpm - a.bpm).abs() < 1e-9 {
        return None;
    }
    let own = a.bpm;
    a.bar *= own / bpm;
    a.bpm = bpm;
    Some(own)
}

/// [`trust_catalogue`], then a grid whose tempo the catalogue says too is sure enough to blend on, however its
/// beats fit: a same-tempo pair flipped blend, echo, blend as one grid's fit read 0.00, 0.59, 0.99.
pub fn confirm(a: &mut super::Aura, catalogue_bpm: f64) {
    trust_catalogue(a, catalogue_bpm);
    if a.grid && octave_against(a.bpm, catalogue_bpm) == Some(1.0) {
        a.confidence = a.confidence.max(TRUST_GRID);
    }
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

/// The music models an embedding comes from, each in its own slot: DJ Sugar's own ([`super::embed`], learned from
/// DJ sets and playlists) first; CLAP's is commercial-OK and published with the app's parts; EffNet-Discogs is
/// non-commercial, so used only where the listener downloaded it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Sugar,
    Clap,
    EffNetDiscogs,
}

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Model::Sugar => super::embed::NAME,
            Model::Clap => "clap_audio",
            Model::EffNetDiscogs => "effnet_discogs",
        }
    }

    /// The sample rate and seconds of one window the model takes, as mono samples (its mel front is in it).
    fn window(self) -> (u32, usize) {
        match self {
            Model::Sugar => (11_025, 10),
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
            let said: Vec<String> = m.tempos.iter().map(|(w, b)| format!("{} {b:.1}", w.name())).collect();
            if !said.is_empty() {
                s += &format!(" (tempo by {})", said.join(", "));
            }
            if reconciled(f.bpm, f.grid >= TRUST_GRID, m.bpm) != f.bpm {
                s += &format!(", the grid at {:.2}x: mixed at the catalogue's tempo", f.bpm / m.bpm);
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

/// Every song's profile known, by its library key.
pub fn known(s: &crate::state::State) -> impl Iterator<Item = (&String, &Profile)> {
    s.profiles.known.iter()
}

impl Profiles {
    /// Starts on a song: its features read again from `aura` each time (they grow as its analysis comes in: the
    /// waveform as it decodes, then its grid, phrases, beats and stems), the catalogues and the embedding asked
    /// for once, on the worker. True when the features changed.
    pub fn ask(&mut self, key: &str, ask: meta::Ask, path: Option<&Path>, aura: &Aura) -> bool {
        self.take();
        let now = features(aura);
        if let Some(p) = self.known.get_mut(key) {
            let changed = p.features != now;
            p.features = now;
            return changed;
        }
        self.known.insert(key.to_owned(), Profile { features: now, ..Profile::default() });
        let (jobs, _) = self.worker.get_or_insert_with(start);
        let _ = jobs.send(Job { key: key.to_owned(), ask, path: path.map(Path::to_path_buf) });
        true
    }

    /// Files a song's profile as the worker would.
    #[cfg(test)]
    pub fn put(&mut self, key: &str, p: Profile) {
        self.known.insert(key.to_owned(), p);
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
        // Network and parsing nobody waits on: the small cores, at low priority.
        djsugar_engine::background::lower_priority();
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
    let own = super::embed::ready();
    let other = if own { None } else { session() };
    if !own && other.is_none() {
        return None;
    }
    // A song whose spectra were read already needs no second decode.
    if let Some(e) = own.then(|| super::sound::of(path)).flatten().and_then(|s| super::embed::embed(&s.heard)) {
        return Some(Embedding { model: Model::Sugar, values: e.into() });
    }
    let track = sugar_decode::file(path).ok()?;
    if own {
        let wave = mono(&track.frames, track.rate, 11_025);
        let e = super::embed::embed_mono(&wave)?;
        return Some(Embedding { model: Model::Sugar, values: e.into() });
    }
    let (model, s) = other?;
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

    /// The log's PULVO (123.3 for 92), Thelei Tattoo (93.3 for 140), Beverly Hills (134.6 for 100, grid 0.96).
    #[test]
    fn a_grid_on_another_metric_level_takes_the_catalogue_however_sure() {
        assert_eq!(reconciled(123.3, true, 92.0), 92.0);
        assert_eq!(reconciled(93.3, false, 140.0), 140.0, "2:3");
        assert_eq!(reconciled(134.6, true, 100.0), 100.0, "4:3, a sure grid too");
        assert_eq!(reconciled(69.0, true, 92.0), 92.0, "3:4");
        assert_eq!(reconciled(184.0, true, 92.0), 92.0, "an octave");
        assert_eq!(reconciled(110.0, true, 92.0), 110.0, "no simple ratio: a sure grid holds");
        assert_eq!(reconciled(110.0, false, 92.0), 92.0, "an unsure one does not");
        assert_eq!(reconciled(140.1, true, 140.0), 140.1, "agreeing");
        assert_eq!(reconciled(93.3, false, 0.0), 93.3, "no catalogue");
    }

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

    fn aura_of(detail: &[[u8; 4]], grid: Option<sugar_analysis::Grid>) -> Aura {
        super::super::aura(&super::super::Facts {
            detail,
            per: 256,
            grid,
            rate: 48_000,
            frames: detail.len() * 256,
            key: None,
            phrases: &[],
            lufs: None,
            genre: None,
            stems: false,
            vocals: None,
            vocal_rate: 0.0,
            downbeats: &[],
            grid_fit: f32::NAN,
        })
    }

    /// A minute of sound, louder in its second half, as a deck's waveform draws it.
    fn minute() -> Vec<[u8; 4]> {
        (0..48_000 * 60 / 256)
            .map(|i| if i < 48_000 * 30 / 256 { [60, 30, 30, 20] } else { [200, 90, 80, 60] })
            .collect()
    }

    #[test]
    fn a_profile_has_its_shape_from_the_waveform_alone() {
        // Decoded, no beats, key or stems yet: the energy curve and tone are already there.
        let f = features(&aura_of(&minute(), None));
        assert!(f.energy.len() >= 3, "{} phrases", f.energy.len());
        assert!(f.dynamics > 0.1 && f.energy_mean > 0.2, "{f:?}");
        assert!(f.bass.0 > 0.0 && f.bright.0 > 0.0);
        assert_eq!(f.grid, 0.0);
    }

    #[test]
    fn a_profile_is_read_again_as_the_analysis_comes_in() {
        let mut p = Profiles::default();
        // Known already, so the worker is not asked again.
        p.known.insert("song".into(), Profile { features: features(&aura_of(&[], None)), ..Profile::default() });
        assert!(p.known["song"].features.energy.is_empty());
        let ask = || meta::Ask { seconds: 60.0, ..meta::Ask::default() };
        assert!(p.ask("song", ask(), None, &aura_of(&minute(), None)));
        assert!(!p.known["song"].features.energy.is_empty());
        let grid = Some(sugar_analysis::Grid { bpm: 124.0, first_beat: 0.0 });
        assert!(p.ask("song", ask(), None, &aura_of(&minute(), grid)));
        assert_eq!(p.known["song"].features.bpm, 124.0);
        // Nothing new: unchanged.
        assert!(!p.ask("song", ask(), None, &aura_of(&minute(), grid)));
        assert!(p.worker.is_none());
    }

    #[test]
    fn the_catalogues_tempo_is_there_before_the_profile() {
        let file = std::path::Path::new("/c/youtube_cache/tidal427409920.flac");
        let said = |id: &str| (id == "427409920").then_some(75.0f32);
        assert_eq!(catalogue_tempo(0.0, Some(file), said), 75.0, "TIDAL's row tempo before the profile came");
        assert_eq!(catalogue_tempo(76.0, Some(file), said), 76.0, "the profile's when it has one");
        assert_eq!(catalogue_tempo(0.0, Some(std::path::Path::new("/m/song.mp3")), said), 0.0);
        assert_eq!(catalogue_tempo(0.0, None, said), 0.0);
        // Then the grid read at double time is mixed at the catalogue's.
        assert_eq!(reconciled(150.0, true, catalogue_tempo(0.0, Some(file), said)), 75.0);
    }

    #[test]
    fn the_catalogue_tells_a_grid_at_half_or_double_time() {
        assert_eq!(octave_against(120.5, 120.0), Some(1.0));
        assert_eq!(octave_against(262.0, 131.0), Some(2.0));
        assert_eq!(octave_against(64.0, 128.0), Some(0.5));
        assert_eq!(octave_against(104.4, 131.0), None);
        assert_eq!(octave_against(104.4, 0.0), None);
    }

    #[test]
    fn an_unsure_grid_takes_the_catalogue_tempo() {
        let at = |bpm: f64, confidence: f32| {
            let a = aura_of(&minute(), Some(sugar_analysis::Grid { bpm, first_beat: 0.0 }));
            super::super::Aura { grid: true, confidence, bar: 240.0 / bpm, ..a }
        };
        let mut a = at(133.7, 0.35);
        assert_eq!(trust_catalogue(&mut a, 100.0), Some(133.7));
        assert!((a.bpm - 100.0).abs() < 1e-9 && (a.bar - 2.4).abs() < 1e-9);
        let mut sure = at(140.1, 0.59);
        assert_eq!(trust_catalogue(&mut sure, 140.0), None, "agreeing is kept");
        sure.confidence = 0.9;
        assert_eq!(trust_catalogue(&mut sure, 100.0), None, "a sure grid is kept");
        let mut misread = at(134.6, 0.96);
        assert_eq!(trust_catalogue(&mut misread, 100.0), Some(134.6), "a sure 4:3 is not");
        assert!((misread.bar - 2.4).abs() < 1e-9);
    }
}
