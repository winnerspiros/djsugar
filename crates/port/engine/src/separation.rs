//! Stem separation inside DJ Sugar (`crates/separation`), without Python: Spleeter whenever a track loads, so its
//! stems are there within a second or two from where the DJ will play; then SCNet in the background, much cleaner,
//! kept in the cache and taking over once done. Models download to [`models_dir`] when first needed ([`set_fetch`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use djsugar_separation::{scnet, spleeter};

use crate::dsp::Lr4;
use crate::stems::{
    default_info, split, split_drums, to_i16, Quality, StemFrame, Stems, CHUNK, KICK_SPLIT_HZ, MAX_STEMS,
};
use crate::track::Audio;

/// The Spleeter weights (`scripts/models/convert_spleeter.py`).
pub const SPLEETER: &str = "spleeter-4stems.safetensors";

/// Each model file and its SHA-256, as the `stem-models` release of DJ Sugar
/// has them (`.github/workflows/stem-models.yml`).
pub const MODELS: [(&str, &str); 2] = [
    (SPLEETER, "4f3c1011feda8f2cccaef9735fad04f272c87bd5ad0a93dd53a3d622c4ed31c5"),
    (SCNET, "5312c3be6fb32144d6ff4df9f44c7ec86c31f6a51449953c402874c330adfaaf"),
];
/// SCNet's weights (Tong et al. 2024, MIT), from the authors' checkpoint.
pub const SCNET: &str = "scnet-4stems.safetensors";
/// Seconds SCNet separates at a time: what it was trained on.
const SCNET_SEGMENT: f32 = 11.0;

/// Downloads a model file: `(name, sha256, to)`. The app sets it, so the
/// engine itself never goes online.
pub type Fetch = dyn Fn(&str, &str, &Path) -> Result<(), String> + Send + Sync;

static FETCH: OnceLock<Box<Fetch>> = OnceLock::new();

/// Sets how missing model files are downloaded.
pub fn set_fetch(fetch: Box<Fetch>) {
    let _ = FETCH.set(fetch);
}

/// The model file `name`, downloaded first if it isn't yet (one download
/// at a time), checked against its SHA-256 in `models`.
pub(crate) fn model_or_fetch(name: &str, models: &[(&str, &str)]) -> Result<PathBuf, String> {
    static DOWNLOADING: Mutex<()> = Mutex::new(());
    let _turn = DOWNLOADING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = model(name) {
        return Ok(p);
    }
    let fetch = FETCH.get().ok_or("the models aren't downloaded")?;
    let (_, sha) = models.iter().find(|(n, _)| *n == name).ok_or("unknown model")?;
    let dir = models_dir().ok_or("no folder for the models")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(name);
    let part = path.with_extension("part");
    let result = fetch(name, sha, &part).and_then(|()| std::fs::rename(&part, &path).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result.map(|()| path).map_err(|e| format!("couldn't download {name}: {e}"))
}

/// Has the models that split tracks on hand, downloading them if they aren't yet.
pub fn fetch() -> Result<(), String> {
    MODELS.iter().try_for_each(|(name, _)| model_or_fetch(name, &MODELS).map(drop))
}

/// Where the separation models are kept: `DJSUGAR_MODELS`, else `models`
/// in the cache folder (they can always be downloaded again).
pub fn models_dir() -> Option<PathBuf> {
    match std::env::var_os("DJSUGAR_MODELS") {
        Some(d) => Some(PathBuf::from(d)),
        None => crate::cache::models_dir(),
    }
}

/// The model file `name`, if it has been downloaded.
pub fn model(name: &str) -> Option<PathBuf> {
    let p = models_dir()?.join(name);
    p.is_file().then_some(p)
}

/// Whether loaded tracks are separated with Spleeter (Settings › Analysis ›
/// Stems on load); on unless the app turns it off.
static ON_LOAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether SCNet makes cleaner stems after Spleeter's (Settings › Analysis); on unless the app turns it off.
static HIGH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_high_in_background(on: bool) {
    HIGH.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn high_in_background() -> bool {
    HIGH.load(std::sync::atomic::Ordering::Relaxed)
}

/// The most bytes of high-quality stems kept in the cache; 0 keeps all.
static CACHE_LIMIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(DEFAULT_CACHE_LIMIT);

/// 10 GB: about 150 tracks of five minutes.
pub const DEFAULT_CACHE_LIMIT: u64 = 10 << 30;

/// Sets whether tracks loaded from now on get stems at once.
pub fn set_on_load(on: bool) {
    ON_LOAD.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether tracks get stems when they load.
pub fn on_load() -> bool {
    ON_LOAD.load(std::sync::atomic::Ordering::Relaxed)
}

/// Sets the most bytes of high-quality stems kept (0 for no limit); the
/// cache is trimmed to it after each separation.
pub fn set_cache_limit(bytes: u64) {
    CACHE_LIMIT.store(bytes, std::sync::atomic::Ordering::Relaxed);
}

/// The most bytes of high-quality stems kept; 0 for no limit.
pub fn cache_limit() -> u64 {
    CACHE_LIMIT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Trims the kept stems to [`cache_limit`], keeping those of `keep`.
pub fn trim_cache(keep: &[PathBuf]) -> usize {
    match cache_limit() {
        0 => 0,
        limit => crate::cache::trim_stems(limit, keep),
    }
}

/// Samples of the drums before a chunk that the kick/hi-hat split runs
/// over first, so its filters have settled where the chunk starts.
const SPLIT_LEAD: usize = 8192;

/// Spleeter's stems ([`spleeter::STEMS`]: vocals, drums, bass, other) for
/// each of ours (drums, bass, other, vocals).
const FROM_SPLEETER: [usize; 4] = [1, 2, 3, 0];

/// The Spleeter networks, loaded once.
pub(crate) fn spleeter_net() -> Result<Arc<spleeter::cpu::Net>, String> {
    static NET: Mutex<Option<Arc<spleeter::cpu::Net>>> = Mutex::new(None);
    let mut net = NET.lock().unwrap();
    if let Some(n) = net.as_ref() {
        return Ok(n.clone());
    }
    let path = model_or_fetch(SPLEETER, &MODELS)?;
    let bytes = crate::packed::read(&path)?;
    let n = Arc::new(spleeter::cpu::Net::load(&bytes)?);
    // All the cores but two, at low priority: the decks' audio and the screen keep theirs, the rest separates.
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    spleeter::cpu::set_threads(cores.saturating_sub(2).max(1));
    *net = Some(n.clone());
    Ok(n)
}

/// SCNet, loaded once.
fn scnet_net() -> Result<Arc<scnet::Net>, String> {
    static NET: Mutex<Option<Arc<scnet::Net>>> = Mutex::new(None);
    let mut net = NET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(n) = net.as_ref() {
        return Ok(n.clone());
    }
    let bytes = crate::packed::read(&model_or_fetch(SCNET, &MODELS)?)?;
    // Its threads give way to the sound and the screen, as the one that asks does.
    scnet::on_thread_start(|_| crate::background::lower_priority());
    let n = Arc::new(scnet::Net::load(&bytes)?);
    *net = Some(n.clone());
    Ok(n)
}

/// Separates the track at `path` with SCNet into the stems cache, then gives the loaded `audio` those stems in
/// place of Spleeter's. Does nothing if the cache has them already; stops when `keep_going` turns false.
pub fn separate_high(path: &Path, audio: &Audio, keep_going: impl Fn() -> bool) -> Result<(), String> {
    use crate::stems::StemSource;
    if crate::stems::find(path).is_some() || audio.is_empty() {
        return Ok(());
    }
    let dir = crate::cache::stems_dir(path).ok_or("no cache folder")?;
    let _heavy = crate::background::heavy();
    if !keep_going() || crate::stems::find(path).is_some() {
        return Ok(());
    }
    let net = scnet_net()?;
    let began = std::time::Instant::now();
    let (rate, model_rate) = (audio.sample_rate, djsugar_separation::SAMPLE_RATE);
    let resample = |x: &[f32], from, to| djsugar_separation::resample(x, from, to);
    let [mut l, mut r] = channels(audio);
    if rate != model_rate {
        (l, r) = (resample(&l, rate, model_rate)?, resample(&r, rate, model_rate)?);
    }
    let secs = l.len() as f64 / f64::from(model_rate);
    crate::note(&format!("scnet: separating {secs:.0} s of track (loaded in {} ms)", began.elapsed().as_millis()));
    let told = std::sync::atomic::AtomicUsize::new(0);
    let going = |done: usize, all: usize| {
        // A note each quarter, so a slow phone shows in the log.
        let quarter = done * 4 / all.max(1);
        if quarter > told.swap(quarter, std::sync::atomic::Ordering::Relaxed) && quarter < 4 {
            crate::note(&format!("scnet: {}% in {:.0} s", quarter * 25, began.elapsed().as_secs_f64()));
        }
        keep_going()
    };
    // The stems play as each stretch is done, taking over from Spleeter's there; at another rate (YouTube's 48 kHz)
    // brought to the track's on the way, linearly, until the whole is done and properly resampled in the cache.
    let live = audio.stems().is_some().then(|| {
        let mut info = default_info();
        split_drums(&mut info);
        Arc::new(Stems::separated(info, rate, audio.len(), Quality::High))
    });
    let given = live.as_ref().is_some_and(|u| audio.stems().is_some_and(|s| s.set_upgrade(u.clone())));
    let mut low = Lr4::lowpass(rate as f64, KICK_SPLIT_HZ);
    let mut pending: Vec<StemFrame> = Vec::with_capacity(CHUNK);
    let mut chunk = 0;
    let step = f64::from(model_rate) / f64::from(rate);
    let (mut prev, mut seen, mut made) = ([[0.0f32; 2]; 4], 0usize, 0usize);
    let done = |_: usize, parts: [[&[f32]; 2]; 4]| {
        let Some(up) = live.as_ref().filter(|_| given) else { return };
        for i in 0..parts[0][0].len() {
            let cur: [[f32; 2]; 4] = std::array::from_fn(|s| [parts[s][0][i], parts[s][1][i]]);
            if seen == 0 {
                prev = cur;
            }
            // Every frame at the track's rate that falls between the last model frame and this one.
            while made < audio.len() && made as f64 * step <= seen as f64 {
                let f = (made as f64 * step - (seen as f64 - 1.0)).clamp(0.0, 1.0) as f32;
                let at = |s: usize| std::array::from_fn::<f32, 2, _>(|c| prev[s][c] + (cur[s][c] - prev[s][c]) * f);
                let (k, h) = split(&mut low, at(0));
                pending.push([k.map(to_i16), at(1).map(to_i16), at(2).map(to_i16), at(3).map(to_i16), h.map(to_i16)]);
                made += 1;
                if pending.len() == CHUNK {
                    up.fill(chunk, std::mem::replace(&mut pending, Vec::with_capacity(CHUNK)).into_boxed_slice());
                    chunk += 1;
                }
            }
            prev = cur;
            seen += 1;
        }
    };
    let Some(stems) = scnet::separate_with(&net, [&l, &r], SCNET_SEGMENT, going, done) else {
        crate::note(&format!(
            "scnet: stopped after {:.0} s, the deck took another track",
            began.elapsed().as_secs_f64()
        ));
        return Ok(());
    };
    drop((l, r));
    if let Some(up) = live.filter(|_| given) {
        up.fill(chunk, pending.into_boxed_slice());
        up.finish();
    }
    // Written aside and moved in whole, so a half-written separation is never taken for one.
    let part = dir.with_extension("part");
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;
    for (name, [sl, sr]) in scnet::STEMS.iter().zip(stems) {
        let (sl, sr) = if rate == model_rate {
            (sl, sr)
        } else {
            let fit = |x: &[f32]| -> Result<Vec<f32>, String> {
                let mut y = resample(x, model_rate, rate)?;
                y.resize(audio.len(), 0.0);
                Ok(y)
            };
            (fit(&sl)?, fit(&sr)?)
        };
        crate::recorder::write_flac(&part.join(format!("{name}.flac")), rate, &sl, &sr).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&part, &dir).map_err(|e| e.to_string())?;
    crate::note(&format!("scnet: {secs:.0} s of track separated in {:.0} s", began.elapsed().as_secs_f64()));
    let Some(source @ StemSource::Files(_)) = crate::stems::find(path) else {
        return Err("the separated stems went missing".into());
    };
    if given {
        return Ok(());
    }
    crate::loader::load_stems(audio, &source, keep_going)
}

/// The track's channels, whole.
pub(crate) fn channels(audio: &Audio) -> [Vec<f32>; 2] {
    let mut l = Vec::with_capacity(audio.len());
    let mut r = Vec::with_capacity(audio.len());
    for f in audio.decoded_chunks().flatten() {
        l.push(f[0]);
        r.push(f[1]);
    }
    [l, r]
}

/// Separates the decoded `audio` with Spleeter and gives it the stems, which play at once: the stretch
/// around frame `from` is separated first, in about a second, and the original plays wherever the stems
/// aren't there yet. Does nothing if the audio has stems already. Stops when `keep_going` turns false.
pub fn separate_fast(audio: &Audio, from: usize, keep_going: impl Fn() -> bool) -> Result<(), String> {
    if audio.stems().is_some() || audio.is_empty() {
        return Ok(());
    }
    let net = spleeter_net()?;
    let rate = audio.sample_rate;
    let mut info = default_info();
    split_drums(&mut info);
    let stems = Arc::new(Stems::separated(info, rate, audio.len(), Quality::Fast));
    if !audio.set_stems(stems.clone()) {
        return Ok(());
    }
    let [l, r] = channels(audio);
    let model_rate = djsugar_separation::SAMPLE_RATE;
    // Our stems, with the drums split, for `n` frames from `lead` on.
    #[allow(clippy::needless_range_loop)] // frame by frame across the stems
    let frames = |parts: &[[&[f32]; 2]], lead: usize| -> Box<[StemFrame]> {
        let mut low = Lr4::lowpass(rate as f64, KICK_SPLIT_HZ);
        let n = parts[0][0].len();
        let mut out = Vec::with_capacity(n - lead);
        for i in 0..n {
            let at = |s: usize| [parts[FROM_SPLEETER[s]][0][i], parts[FROM_SPLEETER[s]][1][i]];
            let drums = at(0);
            let (k, h) = split(&mut low, drums);
            if i < lead {
                continue;
            }
            let mut f: StemFrame = [[0; 2]; MAX_STEMS];
            f[0] = k.map(to_i16);
            for s in 1..4 {
                f[s] = at(s).map(to_i16);
            }
            f[4] = h.map(to_i16);
            out.push(f);
        }
        out.into_boxed_slice()
    };
    if rate == model_rate {
        let complete = spleeter::separate_in_chunks(&*net, [&l, &r], from, CHUNK, SPLIT_LEAD, |k, parts| {
            let lead = (k * CHUNK).min(SPLIT_LEAD);
            stems.fill(k, frames(&parts, lead));
            keep_going()
        });
        if complete {
            stems.finish();
        }
        return Ok(());
    }
    // Another rate: separate at the model's and bring the stems back, all
    // at once.
    let resample = |x: &[f32], from_rate, to_rate| djsugar_separation::resample(x, from_rate, to_rate);
    let (l, r) = (resample(&l, rate, model_rate)?, resample(&r, rate, model_rate)?);
    let from = (from as f64 * model_rate as f64 / rate as f64) as usize;
    let separated = spleeter::separate(&*net, [&l, &r], from, |_, _| {});
    if !keep_going() {
        return Ok(());
    }
    let back: Vec<[Vec<f32>; 2]> = separated
        .iter()
        .map(|[sl, sr]| {
            let fit = |x: &[f32]| -> Result<Vec<f32>, String> {
                let mut y = resample(x, model_rate, rate)?;
                y.resize(audio.len(), 0.0);
                Ok(y)
            };
            Ok([fit(sl)?, fit(sr)?])
        })
        .collect::<Result<_, String>>()?;
    for (k, start) in (0..audio.len()).step_by(CHUNK).enumerate() {
        let end = (start + CHUNK).min(audio.len());
        let lead = start.min(SPLIT_LEAD);
        let parts: Vec<[&[f32]; 2]> =
            back.iter().map(|[sl, sr]| [&sl[start - lead..end], &sr[start - lead..end]]).collect();
        stems.fill(k, frames(&parts, lead));
    }
    stems.finish();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the Spleeter weights: `DJSUGAR_MODELS=<folder with
    /// spleeter-4stems.safetensors> cargo test -p djsugar-engine -- --ignored spleeter_on`.
    #[test]
    #[ignore]
    fn spleeter_on_load_fills_the_stems_from_the_cue() {
        let audio = crate::synth::render_with(124.0, 0.25, 60.0, 5);
        let audio =
            Audio::from_frames(djsugar_separation::SAMPLE_RATE, audio.decoded_chunks().flatten().copied().collect());
        let t = std::time::Instant::now();
        separate_fast(&audio, 30 * 44_100, || true).unwrap();
        println!("60 s separated in {:.2} s", t.elapsed().as_secs_f64());
        let stems = audio.stems().unwrap();
        assert!(stems.is_complete());
        assert_eq!(stems.count(), 5);
        assert_eq!(stems.quality, Quality::Fast);
        // The stems add up to the track.
        let i = 20 * 44_100;
        let (orig, all) = (audio.frame(i), stems.mix(i, &[0.0; MAX_STEMS], || [0.0; 2]));
        assert!((orig[0] + all[0]).abs() < 2e-3, "{orig:?} {all:?}");
        // The synth's drums are mostly kick and hats: muting both takes out most of it.
        let rms = |g: [f32; MAX_STEMS]| {
            let e: f32 = (0..44_100 * 10).map(|k| stems.mix(i + k, &g, || audio.frame(i + k))[0].powi(2)).sum();
            e.sqrt()
        };
        let full = rms([1.0; MAX_STEMS]);
        let no_drums = rms([0.0, 1.0, 1.0, 1.0, 0.0]);
        println!("full {full:.1}, without kick and hats {no_drums:.1}");
        assert!(no_drums < full);
    }

    /// How far weights kept as 8 bits move the stems: `DJSUGAR_WHOLE=<the weights as converted>
    /// DJSUGAR_TRACK=<a track at 44.1 kHz> cargo test -p djsugar-engine -- --ignored packed_weights`.
    #[test]
    #[ignore = "the weights as converted and a track of one's own"]
    fn packed_weights_split_as_the_whole_ones_do() {
        let (Ok(whole), Ok(track)) = (std::env::var("DJSUGAR_WHOLE"), std::env::var("DJSUGAR_TRACK")) else { return };
        let whole = std::fs::read(whole).unwrap();
        let small = std::env::temp_dir().join("djsugar-packed-weights");
        std::fs::write(&small, crate::packed::pack(&whole).unwrap()).unwrap();
        println!("{} bytes whole, {} packed", whole.len(), std::fs::metadata(&small).unwrap().len());
        let small = crate::packed::read(&small).unwrap();
        let audio = crate::decode::decode(Path::new(&track)).unwrap();
        let [l, r] = channels(&audio);
        let n = l.len().min(30 * 44_100);
        let split = |bytes: &[u8]| {
            spleeter::separate(&spleeter::cpu::Net::load(bytes).unwrap(), [&l[..n], &r[..n]], 0, |_, _| {})
        };
        let (a, b) = (split(&whole), split(&small));
        for (s, name) in spleeter::STEMS.iter().enumerate() {
            let power: f32 = a[s][0].iter().map(|v| v * v).sum();
            let off: f32 = a[s][0].iter().zip(&b[s][0]).map(|(x, y)| (x - y) * (x - y)).sum();
            let under = 10.0 * (power / off).log10();
            println!("{name}: the difference is {under:.1} dB under the stem");
            assert!(under > 20.0, "{name}");
        }
    }

    #[test]
    fn checksums_match_the_published_models() {
        let sums = include_str!("../../models/SHA256SUMS");
        for (name, sha) in MODELS {
            assert!(sums.lines().any(|l| l == format!("{sha}  {name}")), "{name}");
        }
    }

    #[test]
    fn spleeter_stems_map_onto_ours() {
        // Ours: drums, bass, other, vocals; Spleeter's: vocals, drums, bass, other.
        for (ours, theirs) in FROM_SPLEETER.iter().enumerate() {
            let name = spleeter::STEMS[*theirs];
            let want = ["drums", "bass", "other", "vocals"][ours];
            assert_eq!(name, want);
        }
    }
}

/// SCNet's network on the NPU, with what is in `dir`, from its next piece: each piece it takes, else the CPU.
/// Opened when first asked, so the memory is only taken once stems are made.
#[cfg(target_os = "android")]
pub(crate) fn scnet_on_npu(dir: &Path) {
    let dir = dir.to_owned();
    let part: OnceLock<Option<djsugar_asr::npu::Part>> = OnceLock::new();
    let said = std::sync::atomic::AtomicBool::new(false);
    scnet::run_elsewhere(Box::new(move |spec, frames| {
        // Built for a whole piece ([`SCNET_SEGMENT`] s: 476 frames); a track's short last piece stays here.
        if frames != 476 {
            return None;
        }
        let part = part.get_or_init(|| {
            djsugar_asr::npu::Part::open(&dir, "scnet.onnx")
                .map_err(|e| crate::note(&format!("scnet: the NPU would not take it: {e}")))
                .ok()
        });
        let got = part.as_ref()?.run(&[(&[1, spec.len() / frames / 4, frames, 4], spec)]);
        match got {
            Ok(out) => {
                if !said.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    crate::note("scnet: separating on the NPU");
                }
                Some(out)
            }
            Err(e) => {
                crate::note(&format!("scnet: a piece went back to the CPU: {e}"));
                None
            }
        }
    }));
}
