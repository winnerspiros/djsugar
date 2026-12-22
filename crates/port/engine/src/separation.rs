//! Stem separation inside DJ Sugar (`crates/separation`), without Python: Spleeter whenever a track loads, so its
//! stems are there within a second or two from where the DJ will play. Stems already in the cache (separated
//! earlier) take over once decoded. The model downloads to [`models_dir`] when first needed ([`set_fetch`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use djsugar_separation::{htdemucs, spleeter};

use crate::stems::{default_info, to_i16, Quality, StemFrame, Stems, CHUNK};
use crate::track::Audio;

/// The Spleeter weights (`scripts/models/convert_spleeter.py`).
pub const SPLEETER: &str = "spleeter-4stems.safetensors";

/// Each model file and its SHA-256, as the `stem-models` release of DJ Sugar
/// has them (`.github/workflows/stem-models.yml`).
pub const MODELS: [(&str, &str); 1] = [(SPLEETER, "4f3c1011feda8f2cccaef9735fad04f272c87bd5ad0a93dd53a3d622c4ed31c5")];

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
    // One on hand is had without waiting for another's download (the aligner's takes minutes).
    if let Some(p) = model(name) {
        return Ok(p);
    }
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

/// Samples before a chunk that the models separate with it and that are then
/// dropped, so each chunk is separated with what leads into it.
const CHUNK_LEAD: usize = 8192;

/// Spleeter's stems ([`spleeter::STEMS`]: vocals, drums, bass, other) for
/// each of ours (drums, bass, other, vocals).
const FROM_SPLEETER: [usize; 4] = [1, 2, 3, 0];

/// The Spleeter networks, once loaded.
static SPLEETER_NET: Mutex<Option<(Arc<spleeter::cpu::Net>, crate::held::Loaded)>> = Mutex::new(None);

/// Lets go of the kept Spleeter networks, made again when next asked for; a user holding it keeps it until done.
pub(crate) fn let_go() -> bool {
    SPLEETER_NET.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().is_some()
}

/// The Spleeter networks, loaded once and kept until let go.
pub(crate) fn spleeter_net() -> Result<Arc<spleeter::cpu::Net>, String> {
    let mut net = SPLEETER_NET.lock().unwrap();
    if let Some((n, _)) = net.as_ref() {
        return Ok(n.clone());
    }
    let path = model_or_fetch(SPLEETER, &MODELS)?;
    let bytes = crate::packed::read(&path)?;
    let n = Arc::new(spleeter::cpu::Net::load(&bytes)?);
    // Half the cores, at low priority: the decks' audio, the screen and the rest of the phone keep theirs.
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    spleeter::cpu::set_threads((cores / 2).max(1));
    *net = Some((n.clone(), crate::held::Loaded::new("Spleeter", "the CPU", bytes.len() as u64)));
    Ok(n)
}

/// Where this phone's NPU and GPU runtimes and HTDemucs are, once the app has them.
static NPU: OnceLock<PathBuf> = OnceLock::new();

/// HTDemucs's core exported for LiteRT's GPU delegate (`htdemucs_g`): the STFT and its inverse stay here.
pub const GPU_PART: &str = "htdemucs.tflite";
/// HTDemucs compiled for the NPU.
pub const NPU_PART: &str = "htdemucs.onnx";

/// Where a model is tried, in turn: the NPU part first, its answers proven on the phone, then the GPU (whose Beat
/// This! gave logits that were not numbers on a Snapdragon 8 Gen 2). The CPU takes the tracks where neither does.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn routes(gpu: bool, npu: bool) -> Vec<Route> {
    [(Route::Npu, npu), (Route::Gpu, gpu)].into_iter().filter_map(|(r, on)| on.then_some(r)).collect()
}

/// Why a model may not be loaded onto the GPU now, if it may not. Compiling its programs keeps the GPU the screen is
/// drawn with busy (frames of 100-560 ms for 12 s), so it never starts while a song plays; HTDemucs's takes minutes,
/// so only on a charger too. Programs kept from an earlier load are read back in a moment, any time.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn gpu_held(compiled: bool, playing: bool, minutes: bool, charging: bool) -> Option<&'static str> {
    if compiled {
        None
    } else if playing {
        Some("its programs are not compiled yet, which would stall the screen while a song plays")
    } else if minutes && !charging {
        Some("compiling its programs takes minutes, so it waits for a charger with nothing playing")
    } else {
        None
    }
}

/// A chip a model can run on, besides the CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Gpu,
    Npu,
}

impl Route {
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Route::Gpu => "the GPU",
            Route::Npu => "the NPU",
        }
    }
}

/// Runs the HTDemucs on the GPU or the NPU, with what is in `dir`, from the next track on.
pub fn set_npu(dir: PathBuf) {
    // The NPU side finds its half of QNN here.
    std::env::set_var("ADSP_LIBRARY_PATH", &dir);
    // The GPU's compiled programs: the first load compiles them, for seconds; later loads read them back.
    #[cfg(target_os = "android")]
    if let Some(cache) = crate::cache::cache_dir() {
        djsugar_infer::litert::set_cache(cache.join("gpu"));
    }
    let _ = NPU.set(dir);
    // Loaded when a stems job first asks, not now: held from launch it kept 145 MB for a session that may make no
    // stems at all.
    crate::note("stems: HTDemucs's parts are here, loaded when stems are first wanted");
}

/// How long loaded HTDemucs waits for the next stems job before letting its memory go.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
const DEMUCS_KEPT: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether HTDemucs, last used `idle` ago and held elsewhere by `users` jobs, should let its memory go now.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn let_demucs_go(idle: std::time::Duration, users: usize) -> bool {
    users == 0 && idle >= DEMUCS_KEPT
}

/// The HTDemucs on this phone's GPU or NPU, once its parts are on hand and it loaded; None elsewhere, or where both
/// refused it or it failed once (Spleeter then does every track).
#[cfg(target_os = "android")]
fn demucs() -> Option<Arc<Demucs>> {
    use std::sync::atomic::Ordering::Relaxed;
    /// None until HTDemucs is asked for with its parts on hand; then loading (Spleeter meanwhile), loaded or refused.
    enum State {
        Loading,
        Ready(Arc<Demucs>),
        Refused,
        /// The GPU's compile was put off: asked again with the next stems job.
        Waiting,
    }
    static NET: Mutex<Option<State>> = Mutex::new(None);
    static USED: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let lock = || NET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let used = || *USED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::time::Instant::now());
    {
        let mut net = lock();
        match &*net {
            Some(State::Ready(n)) if n.failed.load(Relaxed) => *net = Some(State::Refused),
            Some(State::Ready(n)) => {
                used();
                return Some(n.clone());
            }
            Some(_) => return None,
            None => {}
        }
        NPU.get().filter(|d| d.join(GPU_PART).is_file() || d.join(NPU_PART).is_file())?;
        *net = Some(State::Loading);
    }
    // Loaded off the lock: a slow or stuck NPU holds back only itself, never a track's stems.
    let dir = NPU.get()?.clone();
    let mut state = State::Refused;
    for route in routes(dir.join(GPU_PART).is_file(), dir.join(NPU_PART).is_file()) {
        let file = if route == Route::Gpu { GPU_PART } else { NPU_PART };
        if let Some(why) = djsugar_infer::litert::given_up(&dir, file) {
            crate::note(&format!("stems: {} is passed over for HTDemucs: {why} (remembered)", route.name()));
            continue;
        }
        if route == Route::Gpu {
            let compiled = djsugar_infer::litert::compiled(&dir, GPU_PART);
            let (playing, charging) = (crate::background::playing(), crate::background::charging());
            if let Some(why) = gpu_held(compiled, playing, true, charging) {
                crate::note(&format!("stems: HTDemucs waits for the GPU, Spleeter makes the stems: {why}"));
                state = State::Waiting;
                continue;
            }
            if !compiled {
                crate::note("stems: getting HTDemucs ready on the GPU, once for this app and system (some minutes)");
            }
        }
        crate::note(&format!("stems: loading HTDemucs onto {}", route.name()));
        let began = std::time::Instant::now();
        let opened = match route {
            Route::Gpu => djsugar_infer::litert::Gpu::open(&dir, GPU_PART).map(Core::Gpu),
            Route::Npu => {
                djsugar_asr::npu::set_cool(crate::background::heat() >= crate::background::HOT);
                let opened = djsugar_asr::npu::Part::open(&dir, NPU_PART).map(Core::Npu);
                djsugar_asr::npu::take_loads().iter().for_each(|l| crate::note(&format!("stems: {l}")));
                opened
            }
        };
        match opened {
            Ok(core) => {
                let ms = began.elapsed().as_millis();
                crate::note(&format!("stems: HTDemucs on {}, loaded in {ms} ms", route.name()));
                let on_disk = [dir.join(file), dir.join(file).with_extension("bin")];
                let _loaded = crate::held::Loaded::new("HTDemucs", route.name(), crate::held::file_bytes(&on_disk));
                state = State::Ready(Arc::new(Demucs { core, route, failed: false.into(), _loaded }));
                break;
            }
            Err(e) => crate::note(&format!("stems: {} would not take HTDemucs: {e}", route.name())),
        }
    }
    let ready = if let State::Ready(n) = &state { Some(n.clone()) } else { None };
    *lock() = if let State::Waiting = state { None } else { Some(state) };
    if ready.is_some() {
        used();
        // Looks every few seconds while loaded, and is gone with the model: nothing wakes once it is let go.
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let idle = USED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .map_or(std::time::Duration::ZERO, |t| t.elapsed());
            let mut net = lock();
            let Some(State::Ready(n)) = &*net else { return };
            if let_demucs_go(idle, Arc::strong_count(n) - 1) {
                *net = None;
                crate::note(&format!("stems: HTDemucs let go after {} s with no stems job", idle.as_secs()));
                return;
            }
        });
    }
    ready
}

/// HTDemucs's core loaded on one chip.
#[cfg(target_os = "android")]
enum Core {
    Gpu(djsugar_infer::litert::Gpu),
    Npu(djsugar_asr::npu::Part),
}

/// The mix length the GPU's HTDemucs was exported for (7.8 s at 44.1 kHz): a piece's first frames of each channel.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
const GPU_MIX: usize = 343_980;

/// The first `len` of each channel of an `n`-frame stereo mix laid channel after channel.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn gpu_mix(mix: &[f32], n: usize, len: usize) -> Vec<f32> {
    mix.chunks(n).flat_map(|c| &c[..len]).copied().collect()
}

/// Rows of `len` waveform frames each made `n` long, the missing end silent.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn pad_wave(wave: Vec<f32>, len: usize, n: usize) -> Vec<f32> {
    wave.chunks(len).flat_map(|c| c.iter().copied().chain(std::iter::repeat_n(0.0, n - len))).collect()
}

/// Whether any output of a piece is not a number: half floats gone wrong, never stems.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn not_numbers(outs: &[Vec<f32>]) -> bool {
    !outs.iter().flatten().all(|x| x.is_finite())
}

#[cfg(target_os = "android")]
impl Core {
    /// The spectrum's masks and the waveform branch's stems for a piece of `n` frames, `steps` STFT columns.
    fn run(&self, mix: &[f32], spectrum: &[f32], n: usize, steps: usize) -> Result<Vec<Vec<f32>>, String> {
        let (mix_shape, mag_shape) = ([1, 2, n], [1, 4, htdemucs::BINS, steps]);
        match self {
            // In the export's order: mix, mag in; spec, wave out.
            Core::Gpu(g) => {
                let outs = g.run_all(&[(&[1, 2, GPU_MIX], &gpu_mix(mix, n, GPU_MIX)), (&mag_shape, spectrum)])?;
                let [spec, wave] = <[Vec<f32>; 2]>::try_from(outs).map_err(|o| format!("{} outputs", o.len()))?;
                Ok(vec![spec, pad_wave(wave, GPU_MIX, n)])
            }
            Core::Npu(p) => p.run_named(&[("mix", &mix_shape, mix), ("mag", &mag_shape, spectrum)]),
        }
    }
}

struct Demucs {
    #[cfg(target_os = "android")]
    core: Core,
    #[cfg(target_os = "android")]
    route: Route,
    #[cfg(target_os = "android")]
    _loaded: crate::held::Loaded,
    /// Set once a piece failed: the track goes on with Spleeter, and so do the next.
    failed: std::sync::atomic::AtomicBool,
}

impl htdemucs::Network for Demucs {
    #[cfg(target_os = "android")]
    fn run(&self, mix: &[f32], spectrum: &[f32]) -> Option<(Vec<f32>, Vec<f32>)> {
        use htdemucs::{Transform, SEGMENT};
        let n = mix.len() / 2;
        if n != SEGMENT {
            return None;
        }
        let steps = Transform::steps(n);
        let chip = self.route.name();
        let mut tries = 0;
        loop {
            crate::background::pause_while_away("stems");
            let away = crate::background::times_away();
            let got = self.core.run(mix, spectrum, n, steps);
            match got {
                Ok(outs) if outs.len() == 2 && not_numbers(&outs) => {
                    let why = "stems that are not numbers";
                    crate::note(&format!(
                        "stems: {chip} failed a piece ({why}); Spleeter goes on and it is not loaded \
                         again until the app or the system changes"
                    ));
                    let file = if self.route == Route::Gpu { GPU_PART } else { NPU_PART };
                    if let Some(dir) = NPU.get() {
                        djsugar_infer::litert::give_up(dir, file, &format!("it gave {why}"));
                    }
                    self.failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    return None;
                }
                Ok(mut outs) if outs.len() == 2 => {
                    if tries > 0 {
                        crate::note(&format!("stems: {chip} took the piece on its second try"));
                    }
                    let wave = outs.pop()?;
                    return Some((outs.pop()?, wave));
                }
                got => {
                    let why = got.err().unwrap_or_else(|| "not two outputs".into());
                    if crate::background::try_piece_again(tries) {
                        let gone = crate::background::times_away() != away;
                        crate::note(&format!(
                            "stems: {chip} failed a piece ({why}){}; trying it once more",
                            if gone { " as the app went to the background" } else { "" }
                        ));
                        tries += 1;
                        continue;
                    }
                    crate::note(&format!("stems: {chip} failed a piece twice: {why}; Spleeter goes on"));
                    self.failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    return None;
                }
            }
        }
    }

    #[cfg(not(target_os = "android"))]
    fn run(&self, _: &[f32], _: &[f32]) -> Option<(Vec<f32>, Vec<f32>)> {
        None
    }
}

/// Only phones have the NPU parts.
#[cfg(not(target_os = "android"))]
fn demucs() -> Option<Arc<Demucs>> {
    None
}

/// Reads frames `start..end` of a track, left and right apart.
type Read<'a> = &'a (dyn Fn(usize, usize) -> [Vec<f32>; 2] + Sync);

/// A track at `rate`, `len` frames read by `native`, as the models' rate sees it. Resampling repeats every period, so
/// each stretch is taken from whole periods of the track's, two to spare: the whole track resampled, to rounding,
/// without ever holding it whole.
pub(crate) struct AtModel<'a> {
    native: Read<'a>,
    len: usize,
    /// `pn` of the track's frames are `pm` of the model's.
    pn: usize,
    pm: usize,
    to_model: Resampler,
}

impl<'a> AtModel<'a> {
    pub(crate) fn new(native: Read<'a>, len: usize, rate: u32) -> Self {
        let model_rate = djsugar_separation::SAMPLE_RATE;
        let g = gcd(rate, model_rate);
        let (pn, pm) = ((rate / g) as usize, (model_rate / g) as usize);
        AtModel { native, len, pn, pm, to_model: Resampler::new(rate, model_rate) }
    }

    /// Frames the track has at the model's rate.
    pub(crate) fn len(&self) -> usize {
        (self.len * self.pm).div_ceil(self.pn)
    }

    /// Frames `s..e` at the model's rate.
    pub(crate) fn read(&self, s: usize, e: usize) -> [Vec<f32>; 2] {
        let (pn, pm) = (self.pn, self.pm);
        let p0 = (s / pm).saturating_sub(2);
        let a1 = ((e.div_ceil(pm) + 2) * pn).min(self.len);
        (self.native)(p0 * pn, a1.max(p0 * pn)).map(|x| {
            let mut y = self.to_model.run(&x);
            y.resize(e - p0 * pm, 0.0);
            y.split_off(s - p0 * pm)
        })
    }
}

/// HTDemucs on a track at `rate` (`len` frames read by `native`) from our frame `from` on: `ready` has each of the
/// track's chunks, with up to [`CHUNK_LEAD`] frames before it, back at `rate`. Only what a piece needs is brought to
/// the model's rate, and back (see [`AtModel`]).
fn demucs_at(
    net: &(impl htdemucs::Network + Sync),
    native: Read<'_>,
    len: usize,
    rate: u32,
    from: usize,
    ready: impl FnMut(usize, Vec<[&[f32]; 2]>) -> bool,
) -> bool {
    at_rate(native, len, rate, from, ready, |len, read, start, fine, back| {
        htdemucs::separate_in_chunks(net, len, read, start, fine, 0, back)
    })
}

/// Spleeter on a track at another rate, chunk by chunk like [`demucs_at`] rather than all before any plays.
fn spleeter_at(
    net: &impl spleeter::Net,
    native: Read<'_>,
    len: usize,
    rate: u32,
    from: usize,
    ready: Ready<'_>,
) -> bool {
    at_rate(native, len, rate, from, ready, |len, read, start, fine, back| {
        spleeter::separate_in_chunks(net, len, read, start, fine, 0, back)
    })
}

type Ready<'a> = &'a mut dyn FnMut(usize, Vec<[&[f32]; 2]>) -> bool;

/// Runs a model at its own rate over a track at `rate`, each chunk of ours brought back as soon as the
/// model's slices under it are done. `model(len, read, start, slice, back)` separates `len` frames.
fn at_rate(
    native: Read<'_>,
    len: usize,
    rate: u32,
    from: usize,
    mut ready: impl FnMut(usize, Vec<[&[f32]; 2]>) -> bool,
    model: impl FnOnce(usize, &(dyn Fn(usize, usize) -> [Vec<f32>; 2] + Sync), usize, usize, Ready<'_>) -> bool,
) -> bool {
    // The model's stems come in slices this long, so a chunk of ours waits on no more pieces than it is under.
    const FINE: usize = 4096;
    let at = AtModel::new(native, len, rate);
    let (pn, pm) = (at.pn, at.pm);
    let model_len = at.len();
    let chunks = len.div_ceil(CHUNK);
    // For each of our chunks: where it starts with its lead, where that is brought back from, and the model's span.
    let need: Vec<(usize, usize, usize, usize)> = (0..chunks)
        .map(|k| {
            let s = k * CHUNK - (k * CHUNK).min(CHUNK_LEAD);
            let e = ((k + 1) * CHUNK).min(len);
            let a0 = (s / pn).saturating_sub(2) * pn;
            let m0 = a0 / pn * pm;
            let m1 = ((e.div_ceil(pn) + 2) * pm).min(model_len);
            (s, a0, m0, m1.max(m0 + 1))
        })
        .collect();
    let from_model = Resampler::new(djsugar_separation::SAMPLE_RATE, rate);
    let read = |s: usize, e: usize| at.read(s, e);
    let mut have: std::collections::HashMap<usize, Vec<[Vec<f32>; 2]>> = std::collections::HashMap::new();
    let mut sent = vec![false; chunks];
    let mut failed = false;
    // Pieces laid from where the chunk at the playhead is brought back from.
    let start = need[(from / CHUNK).min(chunks - 1)].2;
    let complete = model(model_len, &read, start, FINE, &mut |j, parts| {
        have.insert(j, parts.iter().map(|[l, r]| [l.to_vec(), r.to_vec()]).collect());
        for k in 0..chunks {
            let (s, a0, m0, m1) = need[k];
            if sent[k] || !(m0 / FINE..=(m1 - 1) / FINE).all(|j| have.contains_key(&j)) {
                continue;
            }
            sent[k] = true;
            let e = ((k + 1) * CHUNK).min(len);
            let back: Option<Vec<[Vec<f32>; 2]>> = (0..spleeter::STEMS.len())
                .map(|stem| {
                    let one = |c: usize| -> Option<Vec<f32>> {
                        let mut seg = Vec::with_capacity(m1 - m0);
                        for j in m0 / FINE..=(m1 - 1) / FINE {
                            let piece = &have[&j][stem][c];
                            seg.extend_from_slice(
                                &piece[m0.max(j * FINE) - j * FINE..m1.min((j + 1) * FINE) - j * FINE],
                            );
                        }
                        let mut y = from_model.run(&seg);
                        y.resize(e - a0, 0.0);
                        Some(y.split_off(s - a0))
                    };
                    Some([one(0)?, one(1)?])
                })
                .collect();
            let Some(back) = back else {
                failed = true;
                return false;
            };
            if !ready(k, back.iter().map(|[l, r]| [&l[..], &r[..]]).collect()) {
                return false;
            }
        }
        // A slice of the model's goes once every chunk of ours over it is back.
        have.retain(|&j, _| (0..chunks).any(|k| !sent[k] && need[k].2 / FINE <= j && j <= (need[k].3 - 1) / FINE));
        true
    });
    complete && !failed && sent.iter().all(|&s| s)
}

/// Resamples as `djsugar_separation::resample` does, value for value, at a fraction of the cost: the filters are
/// made once rather than on every call, and only their taps that are not zero are run (a tenth of them between
/// 44.1 and 48 kHz). Around the stem model each of a track's slices is resampled there and back.
pub(crate) struct Resampler {
    orig: usize,
    new: usize,
    width: usize,
    kernel_len: usize,
    /// For each output phase, where its first tap that is not zero lies and the taps from there to its last.
    rows: Vec<(usize, Vec<f32>)>,
}

impl Resampler {
    pub(crate) fn new(from: u32, to: u32) -> Self {
        use std::f64::consts::PI;
        let g = gcd(from, to);
        let (orig, new) = ((from / g) as usize, (to / g) as usize);
        let lowpass = 6.0;
        let base = orig.min(new) as f64 * 0.99;
        let width = (lowpass * orig as f64 / base).ceil() as usize;
        let kernel_len = 2 * width + orig;
        let scale = base / orig as f64;
        let rows = (0..new)
            .map(|j| {
                // The phase goes through f32 first, as in the filters it must match.
                let phase = (-(j as f32) / new as f32) as f64;
                let row: Vec<f32> = (0..kernel_len)
                    .map(|k| {
                        let idx = (k as f64 - width as f64) / orig as f64;
                        let t = ((phase + idx) * base).clamp(-lowpass, lowpass);
                        let window = (t * PI / lowpass / 2.0).cos().powi(2);
                        let tp = t * PI;
                        let sinc = if tp.abs() < 1e-10 { 1.0 } else { tp.sin() / tp };
                        (sinc * window * scale) as f32
                    })
                    .collect();
                let first = row.iter().position(|&v| v != 0.0).unwrap_or(0);
                let last = row.iter().rposition(|&v| v != 0.0).map_or(first, |l| l + 1);
                (first, row[first..last].to_vec())
            })
            .collect();
        Self { orig, new, width, kernel_len, rows }
    }

    pub(crate) fn run(&self, samples: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        self.run_into(samples, &mut Vec::new(), &mut out);
        out
    }

    /// As [`Resampler::run`], into `out`, with `padded` to work in: both keep their memory for the next call.
    pub(crate) fn run_into(&self, samples: &[f32], padded: &mut Vec<f32>, out: &mut Vec<f32>) {
        out.clear();
        if self.orig == self.new || samples.is_empty() {
            out.extend_from_slice(samples);
            return;
        }
        let length = samples.len();
        padded.clear();
        padded.resize(self.width + length + self.width + self.orig, 0.0);
        padded[self.width..self.width + length].copy_from_slice(samples);
        let strides = (padded.len() - self.kernel_len) / self.orig + 1;
        let target = ((self.new as f64 * length as f64) / self.orig as f64).ceil() as usize;
        out.reserve(target);
        'all: for s in 0..strides {
            for (first, taps) in &self.rows {
                if out.len() == target {
                    break 'all;
                }
                let input = &padded[s * self.orig + first..][..taps.len()];
                // Summed in the same order, the zero taps left out: the same value to the last bit.
                out.push(input.iter().zip(taps).fold(0.0f32, |sum, (x, k)| sum + x * k));
            }
        }
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// Separates the decoded `audio` with Spleeter and gives it the stems, which play at once: the stretch
/// around frame `from` is separated first, in about a second, and the original plays wherever the stems
/// aren't there yet. Does nothing if the audio has stems already. Stops when `keep_going` turns false.
pub fn separate_fast(audio: &Audio, from: usize, keep_going: impl Fn() -> bool) -> Result<(), String> {
    if audio.stems().is_some() || audio.is_empty() {
        return Ok(());
    }
    let net = spleeter_net()?;
    // Between pieces a warm device gets half its cores, a hot one one core. On a phone each piece waits its turn
    // behind a song's beats and words and takes one core while a song plays; HTDemucs on the NPU waits too, as it
    // warms the same chip.
    let npu = demucs();
    let take = || crate::background::turn(crate::background::Work::Stems);
    let turn = std::cell::RefCell::new(take());
    // Paced to the heat between pieces; in the DJ view the owner waits for them, so they are only slowed.
    let pace = std::cell::RefCell::new(crate::background::Pace::new("stems"));
    let keep_going = || {
        // The NPU refuses work while the app is in the background: the pieces wait for it to come back.
        crate::background::pause_while_away("stems");
        // In the DJ view the owner waits on them: no rests, and the turn is kept but for a song's beats.
        let urgent = !crate::background::player();
        pace.borrow_mut().set_urgent(urgent);
        if !pace.borrow_mut().between(urgent, &keep_going) {
            return false;
        }
        let half = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).max(1);
        let phone = cfg!(target_os = "android") && crate::background::playing();
        spleeter::cpu::set_threads(match crate::background::heat() {
            _ if phone => 1,
            0 => half,
            heat if heat < crate::background::HOT => (half / 2).max(1),
            _ => 1,
        });
        if !keep_going() {
            return false;
        }
        if !urgent
            || crate::background::waiting_before(crate::background::Work::Stems) == Some(crate::background::Work::Beats)
        {
            drop(turn.take());
            turn.replace(take());
        }
        keep_going()
    };
    let rate = audio.sample_rate;
    let stems = Arc::new(Stems::separated(default_info(), rate, audio.len(), Quality::Fast));
    if !audio.set_stems(stems.clone()) {
        return Ok(());
    }
    // The models read the song a stretch at a time from its chunks, never as a copy of the whole.
    let len = audio.decoded();
    let read = |s: usize, e: usize| audio.channels(s, e - s);
    let model_rate = djsugar_separation::SAMPLE_RATE;
    // Our stems for `n` frames from `lead` on.
    let frames = |parts: &[[&[f32]; 2]], lead: usize| -> Box<[StemFrame]> {
        let n = parts[0][0].len();
        (lead..n)
            .map(|i| {
                std::array::from_fn(|s| [parts[FROM_SPLEETER[s]][0][i], parts[FROM_SPLEETER[s]][1][i]].map(to_i16))
            })
            .collect()
    };
    let began = std::time::Instant::now();
    // When the first chunk (where the track plays) was had: how long a stem knob waits after a load.
    let first = std::cell::Cell::new(None);
    // False once the stems are over their budget: the rest of the song plays as it is.
    let fill = |k: usize, f: Box<[StemFrame]>| {
        if first.get().is_none() {
            first.set(Some(began.elapsed()));
        }
        stems.fill(k, f)
    };
    let took = |by: &str| {
        crate::note(&format!(
            "stems: {by}, the first chunk in {} ms, {:.1} s for {:.0} s of sound",
            first.get().unwrap_or_default().as_millis(),
            began.elapsed().as_secs_f32(),
            audio.len() as f32 / rate as f32
        ))
    };
    if rate == model_rate {
        // On the NPU HTDemucs takes its pieces in a few milliseconds each, leaving the cores to the rest.
        if let Some(net) = npu.clone() {
            let complete = htdemucs::separate_in_chunks(&*net, len, read, from, CHUNK, CHUNK_LEAD, |k, parts| {
                let lead = (k * CHUNK).min(CHUNK_LEAD);
                fill(k, frames(&parts, lead)) && keep_going()
            });
            if complete {
                stems.finish();
                took("HTDemucs on the NPU");
            }
            if complete || !net.failed.load(std::sync::atomic::Ordering::Relaxed) {
                return Ok(());
            }
        }
        let complete = spleeter::separate_in_chunks(&*net, len, read, from, CHUNK, CHUNK_LEAD, |k, parts| {
            let lead = (k * CHUNK).min(CHUNK_LEAD);
            fill(k, frames(&parts, lead)) && keep_going()
        });
        if complete {
            stems.finish();
            took("Spleeter");
        }
        return Ok(());
    }
    // Another rate. HTDemucs where it is, each chunk of ours brought back as soon as the pieces under it are done.
    if let Some(net) = npu.clone() {
        let complete = demucs_at(&*net, &read, len, rate, from, |k, parts| {
            fill(k, frames(&parts, (k * CHUNK).min(CHUNK_LEAD))) && keep_going()
        });
        if complete {
            stems.finish();
            took(&format!("HTDemucs on the NPU at {model_rate} Hz from {rate} Hz"));
        }
        if complete || !net.failed.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
    }
    let complete = spleeter_at(&*net, &read, len, rate, from, &mut |k, parts| {
        fill(k, frames(&parts, (k * CHUNK).min(CHUNK_LEAD))) && keep_going()
    });
    if !complete {
        return Ok(());
    }
    stems.finish();
    took(&format!("Spleeter at {model_rate} Hz from {rate} Hz"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stems::MAX_STEMS;

    /// Needs the Spleeter weights: `DJSUGAR_MODELS=<folder with
    /// spleeter-4stems.safetensors> cargo test -p djsugar-engine -- --ignored spleeter_on`.
    #[test]
    #[ignore]
    fn spleeter_on_load_fills_the_stems_from_the_cue() {
        let audio = crate::synth::render_with(124.0, 0.25, 60.0, 5);
        let audio = Audio::from_frames(djsugar_separation::SAMPLE_RATE, audio.decoded_chunks().flatten().collect());
        let t = std::time::Instant::now();
        separate_fast(&audio, 30 * 44_100, || true).unwrap();
        println!("60 s separated in {:.2} s", t.elapsed().as_secs_f64());
        let stems = audio.stems().unwrap();
        assert!(stems.is_complete());
        assert_eq!(stems.count(), 4);
        assert_eq!(stems.quality, Quality::Fast);
        // The stems add up to the track.
        let i = 20 * 44_100;
        let (orig, all) = (audio.frame(i), stems.mix(i, &[0.0; MAX_STEMS], || [0.0; 2]));
        assert!((orig[0] + all[0]).abs() < 2e-3, "{orig:?} {all:?}");
        // Muting the synth's drums takes out some of it.
        let rms = |g: [f32; MAX_STEMS]| {
            let e: f32 = (0..44_100 * 10).map(|k| stems.mix(i + k, &g, || audio.frame(i + k))[0].powi(2)).sum();
            e.sqrt()
        };
        let full = rms([1.0; MAX_STEMS]);
        let no_drums = rms([0.0, 1.0, 1.0, 1.0]);
        println!("full {full:.1}, without drums {no_drums:.1}");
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
        let n = audio.decoded().min(30 * 44_100);
        let [l, r] = audio.channels(0, n);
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

    /// The model's slices for a stub that hands back the sound it read as each of the stems, for `len` frames.
    fn echo_model(
        len: usize,
        read: &(dyn Fn(usize, usize) -> [Vec<f32>; 2] + Sync),
        start: usize,
        fine: usize,
        back: Ready<'_>,
    ) -> bool {
        let pieces = len.div_ceil(fine);
        let first = start / fine;
        (first..pieces).chain(0..first).all(|j| {
            let [l, r] = read(j * fine, ((j + 1) * fine).min(len));
            back(j, (0..spleeter::STEMS.len()).map(|_| [&l[..], &r[..]]).collect())
        })
    }

    /// What the work around the stem model costs per second of sound at 48 kHz, with the model stubbed out:
    /// `cargo test -p djsugar-engine --release --lib -- --ignored --nocapture around_the_model`.
    #[test]
    #[ignore = "a bench"]
    fn around_the_model_costs() {
        let rate = 48_000;
        let secs = 60;
        let native: [Vec<f32>; 2] =
            std::array::from_fn(|c| (0..rate * secs).map(|i| ((i * (c + 3)) as f32 * 0.01).sin() * 0.5).collect());
        let t = std::time::Instant::now();
        let mut kept = 0usize;
        let complete = at_rate(
            &|s, e| [native[0][s..e].to_vec(), native[1][s..e].to_vec()],
            native[0].len(),
            rate as u32,
            0,
            |_, parts| {
                kept += parts[0][0].len();
                true
            },
            echo_model,
        );
        let all = t.elapsed().as_secs_f64() * 1000.0;
        assert!(complete && kept >= rate * secs);
        let t = std::time::Instant::now();
        for _ in 0..10 {
            let _ = djsugar_separation::resample(&native[0][..CHUNK], rate as u32, djsugar_separation::SAMPLE_RATE);
        }
        let one = t.elapsed().as_secs_f64() * 100.0;
        let r = Resampler::new(rate as u32, djsugar_separation::SAMPLE_RATE);
        let t = std::time::Instant::now();
        for _ in 0..10 {
            let _ = r.run(&native[0][..CHUNK]);
        }
        let here = t.elapsed().as_secs_f64() * 100.0;
        println!(
            "around the model: {:.1} ms per second of sound; a chunk resampled by the separation crate in {one:.2} ms, here in {here:.2} ms",
            all / secs as f64
        );
    }

    #[test]
    fn the_resampler_gives_what_the_separation_crate_gives() {
        let sound: Vec<f32> = (0..20_011).map(|i| ((i * 7919 % 1000) as f32 / 500.0 - 1.0) * 0.8).collect();
        for (from, to) in [(48_000, 44_100), (44_100, 48_000), (32_000, 44_100), (44_100, 22_050), (44_100, 44_100)] {
            let r = Resampler::new(from, to);
            for n in [0, 1, 5, 160, 4096, 20_011] {
                let want = djsugar_separation::resample(&sound[..n], from, to).unwrap();
                assert_eq!(r.run(&sound[..n]), want, "{from} to {to}, {n} samples");
            }
        }
    }

    #[test]
    fn the_wrap_around_the_model_gives_back_the_sound_it_read() {
        let rate = 48_000;
        let native: [Vec<f32>; 2] =
            std::array::from_fn(|c| (0..rate * 4).map(|i| ((i * (c + 3)) as f32 * 0.01).sin() * 0.5).collect());
        let mut got = vec![Vec::new(); 2];
        let mut order = Vec::new();
        let complete = at_rate(
            &|s, e| [native[0][s..e].to_vec(), native[1][s..e].to_vec()],
            native[0].len(),
            rate as u32,
            0,
            |k, parts| {
                order.push(k);
                let lead = (k * CHUNK).min(CHUNK_LEAD);
                for c in 0..2 {
                    got[c].extend_from_slice(&parts[0][c][lead..]);
                }
                true
            },
            echo_model,
        );
        assert!(complete);
        assert_eq!(order, (0..native[0].len().div_ceil(CHUNK)).collect::<Vec<_>>());
        for c in 0..2 {
            assert_eq!(got[c].len(), native[c].len());
            // Resampled there and back: the middle is the sound again, closely.
            let off = (1000..native[c].len() - 1000).map(|i| (got[c][i] - native[c][i]).abs()).fold(0.0, f32::max);
            assert!(off < 0.02, "{off}");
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

#[cfg(test)]
mod demucs_at_tests {
    #[test]
    fn htdemucs_lets_its_memory_go_some_seconds_after_the_last_stems_job() {
        let s = std::time::Duration::from_secs;
        assert!(!super::let_demucs_go(s(5), 0), "kept for the next track's stems");
        assert!(!super::let_demucs_go(s(60), 1), "never while a job holds it");
        assert!(super::let_demucs_go(s(30), 0));
    }

    #[test]
    fn htdemucs_goes_to_the_npu_before_the_gpu_and_only_where_its_part_is() {
        use super::{routes, Route};
        assert_eq!(routes(true, true), [Route::Npu, Route::Gpu], "the proven NPU part first");
        assert_eq!(routes(false, true), [Route::Npu]);
        assert_eq!(routes(true, false), [Route::Gpu]);
        assert!(routes(false, false).is_empty(), "Spleeter, on the CPU, then");
    }

    #[test]
    fn the_gpu_compiles_only_while_nothing_plays_and_htdemucs_only_on_a_charger() {
        use super::gpu_held;
        assert!(gpu_held(false, true, false, true).is_some(), "never while a song plays");
        assert!(gpu_held(false, false, false, false).is_none());
        assert!(gpu_held(false, false, true, false).is_some(), "minutes of compile wait for a charger");
        assert!(gpu_held(false, false, true, true).is_none());
        assert!(gpu_held(true, true, true, false).is_none(), "kept programs load at once, any time");
    }

    #[test]
    fn stems_not_numbers_are_refused_and_the_gpu_takes_its_own_mix_length() {
        use super::{gpu_mix, not_numbers};
        assert!(not_numbers(&[vec![0.5; 8], vec![1.0, f32::INFINITY]]));
        assert!(!not_numbers(&[vec![0.5; 8], vec![-1.0; 3]]));
        let mix: Vec<f32> = (0..2 * 6).map(|i| i as f32).collect();
        assert_eq!(gpu_mix(&mix, 6, 4), [0.0, 1.0, 2.0, 3.0, 6.0, 7.0, 8.0, 9.0], "each channel's start");
        assert_eq!(super::pad_wave(vec![1.0, 2.0, 3.0, 4.0], 2, 3), [1.0, 2.0, 0.0, 3.0, 4.0, 0.0]);
    }

    use super::*;

    /// All of the mix to the vocals, by the waveform branch alone.
    struct Vocals;

    impl htdemucs::Network for Vocals {
        fn run(&self, mix: &[f32], _: &[f32]) -> Option<(Vec<f32>, Vec<f32>)> {
            let n = mix.len() / 2;
            let mut wave = vec![0.0; 8 * n];
            wave[6 * n..].copy_from_slice(mix);
            Some((vec![0.0; 16 * htdemucs::BINS * htdemucs::Transform::steps(n)], wave))
        }
    }

    #[test]
    fn chunks_brought_back_match_the_whole_track_brought_back() {
        let (rate, model_rate) = (48_000, djsugar_separation::SAMPLE_RATE);
        let len = 5 * CHUNK + 12_345;
        let native: Vec<f32> =
            (0..len).map(|i| (i as f32 * 0.031).sin() * 0.5 + (i as f32 * 0.0021).sin() * 0.3).collect();
        let model = djsugar_separation::resample(&native, rate, model_rate).unwrap();
        let mut whole: Vec<[Vec<f32>; 2]> = Vec::new();
        let read = |s: usize, e: usize| [model[s..e].to_vec(), model[s..e].to_vec()];
        assert!(htdemucs::separate_in_chunks(&Vocals, model.len(), read, 0, model.len(), 0, |_, parts| {
            whole = parts.iter().map(|[l, r]| [l.to_vec(), r.to_vec()]).collect();
            true
        }));
        let mut want = djsugar_separation::resample(&whole[0][0], model_rate, rate).unwrap();
        want.resize(len, 0.0);
        let mut got = vec![0.0f32; len];
        let mut seen = 0;
        let done = demucs_at(
            &Vocals,
            &|s, e| [native[s..e].to_vec(), native[s..e].to_vec()],
            len,
            rate,
            3 * CHUNK + 999,
            |k, parts| {
                let lead = (k * CHUNK).min(CHUNK_LEAD);
                got[k * CHUNK..k * CHUNK + parts[0][0].len() - lead].copy_from_slice(&parts[0][0][lead..]);
                seen += 1;
                true
            },
        );
        assert!(done);
        assert_eq!(seen, len.div_ceil(CHUNK));
        let err = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 1e-4, "{err}");
    }

    /// Every bin to the vocals.
    struct AllVocals;

    impl spleeter::Net for AllVocals {
        fn estimate(&self, m: Vec<f32>) -> Vec<f32> {
            let mut out = vec![0.0; m.len() * spleeter::STEMS.len()];
            out[..m.len()].copy_from_slice(&m);
            out
        }
    }

    #[test]
    fn spleeter_at_another_rate_comes_chunk_by_chunk_as_the_whole() {
        let (rate, model_rate) = (48_000, djsugar_separation::SAMPLE_RATE);
        let len = 5 * CHUNK + 12_345;
        let native: Vec<f32> = (0..len).map(|i| (i as f32 * 0.031).sin() * 0.5).collect();
        let model = djsugar_separation::resample(&native, rate, model_rate).unwrap();
        let whole = spleeter::separate(&AllVocals, [&model, &model], 0, |_, _| {});
        let mut want = djsugar_separation::resample(&whole[0][0], model_rate, rate).unwrap();
        want.resize(len, 0.0);
        let mut got = vec![0.0f32; len];
        let mut seen = 0;
        let done = spleeter_at(
            &AllVocals,
            &|s, e| [native[s..e].to_vec(), native[s..e].to_vec()],
            len,
            rate,
            3 * CHUNK + 999,
            &mut |k, parts| {
                let lead = (k * CHUNK).min(CHUNK_LEAD);
                got[k * CHUNK..k * CHUNK + parts[0][0].len() - lead].copy_from_slice(&parts[0][0][lead..]);
                seen += 1;
                true
            },
        );
        assert!(done);
        assert_eq!(seen, len.div_ceil(CHUNK));
        let err = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 1e-3, "{err}");
    }
}
