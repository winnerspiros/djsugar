//! Stem separation inside DJ Sugar (`crates/separation`), without Python: HTDemucs whenever a track loads, on the
//! phone's NPU or GPU or through ONNX Runtime on a desktop, from where the DJ will play. Until its parts are on hand
//! the stems wait for them. Stems already in the cache (separated earlier) take over once decoded.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use djsugar_separation::htdemucs;

use crate::stems::{default_info, to_i16, Quality, StemFrame, Stems, CHUNK};
use crate::track::Audio;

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

/// Whether loaded tracks are separated (Settings › Analysis › Stems on load); on unless the app turns it off.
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

/// Where HTDemucs's parts are, once the app has them: the phone's NPU and GPU download, or a desktop's.
static PARTS: OnceLock<PathBuf> = OnceLock::new();

/// HTDemucs's core exported for LiteRT's GPU delegate (`htdemucs_g`): the STFT and its inverse stay here.
pub const GPU_PART: &str = "htdemucs.tflite";
/// HTDemucs compiled for the NPU.
pub const NPU_PART: &str = "htdemucs.onnx";
/// The m8w stems student compiled for the NPU: where its parts are on hand it makes the stems instead of HTDemucs.
pub const M8W_PART: &str = "m8w.onnx";
/// HTDemucs's core for ONNX Runtime on a desktop, the NPU export's fixed shapes (mix [1, 2, SEGMENT], mag
/// [1, 4, 2048, 336]) in full floats for every provider: TensorRT and the QNN NPU halve it themselves.
pub const DESKTOP_PART: &str = "htdemucs.onnx";

/// Where a model is tried, in turn: the NPU part first, its answers proven on the phone, then the GPU (whose Beat
/// This! gave logits that were not numbers on a Snapdragon 8 Gen 2). The stems wait where neither is on hand.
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

/// Where a model runs: a phone's GPU or NPU, or ONNX Runtime on a desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Gpu,
    Npu,
    #[cfg(any(windows, target_os = "linux"))]
    Ort,
}

impl Route {
    #[cfg_attr(not(any(target_os = "android", windows, target_os = "linux")), allow(dead_code))]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Route::Gpu => "the GPU",
            Route::Npu => "the NPU",
            #[cfg(any(windows, target_os = "linux"))]
            Route::Ort => "ONNX Runtime",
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
    set_parts(dir);
}

/// Runs HTDemucs through ONNX Runtime with what is in `dir` (its runtime and [`DESKTOP_PART`]s), from the next track.
pub fn set_desktop(dir: PathBuf) {
    set_parts(dir);
}

fn set_parts(dir: PathBuf) {
    let _ = PARTS.set(dir);
    // Loaded when a stems job first asks, not now: held from launch it kept 145 MB for a session that may make no
    // stems at all.
    crate::note("stems: HTDemucs's parts are here, loaded when stems are first wanted");
}

/// How long loaded HTDemucs waits for the next stems job before letting its memory go.
#[cfg_attr(not(any(target_os = "android", windows, target_os = "linux")), allow(dead_code))]
const DEMUCS_KEPT: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether HTDemucs, last used `idle` ago and held elsewhere by `users` jobs, should let its memory go now.
#[cfg_attr(not(any(target_os = "android", windows, target_os = "linux")), allow(dead_code))]
fn let_demucs_go(idle: std::time::Duration, users: usize) -> bool {
    users == 0 && idle >= DEMUCS_KEPT
}

/// The routes whose HTDemucs parts are in `dir`, in the order they are tried.
#[cfg(target_os = "android")]
fn found(dir: &Path) -> Vec<Route> {
    // m8w, where it is on hand, is the NPU's stems model in HTDemucs's place.
    routes(dir.join(GPU_PART).is_file(), dir.join(NPU_PART).is_file() || dir.join(M8W_PART).is_file())
}

#[cfg(any(windows, target_os = "linux"))]
fn found(dir: &Path) -> Vec<Route> {
    if dir.join(DESKTOP_PART).is_file() {
        vec![Route::Ort]
    } else {
        Vec::new()
    }
}

/// HTDemucs through ONNX Runtime on the first provider of this desktop that takes it.
#[cfg(any(windows, target_os = "linux"))]
fn open_ort(dir: &Path) -> Result<(djsugar_infer::ortgpu::Part, &'static str), String> {
    let providers = djsugar_infer::ortgpu::providers(dir);
    djsugar_infer::ortgpu::Part::open(dir, DESKTOP_PART, &providers).map(|p| (p, DESKTOP_PART))
}

/// None until HTDemucs is asked for with its parts on hand; then loading, loaded or refused.
#[cfg(any(target_os = "android", windows, target_os = "linux"))]
enum State {
    Loading,
    Ready(Arc<Demucs>),
    Refused,
    /// The GPU's compile was put off: asked again with the next stems job.
    #[cfg(target_os = "android")]
    Waiting,
}
#[cfg(any(target_os = "android", windows, target_os = "linux"))]
static NET: Mutex<Option<State>> = Mutex::new(None);
#[cfg(any(target_os = "android", windows, target_os = "linux"))]
static USED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Set once HTDemucs failed to load on the NPU with every idle context let go: the GPU makes the stems this run,
/// compiling whenever nothing plays, and the NPU is not tried again (each try cost ~35 s).
/// Why HTDemucs last waited for the GPU, so the wait is logged once rather than with every stems job.
#[cfg(target_os = "android")]
static WAITED: Mutex<Option<&'static str>> = Mutex::new(None);

#[cfg(target_os = "android")]
static NPU_FULL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Lets HTDemucs's NPU context go if no stems job holds it and none ran for `idle`: true if it did.
#[cfg(target_os = "android")]
pub(crate) fn let_go_npu(idle: std::time::Duration) -> bool {
    let mut net = NET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(State::Ready(n)) = &*net else { return false };
    let since = USED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).map(|t| t.elapsed());
    if !matches!(n.core, Core::Npu(_) | Core::M8w(_)) || Arc::strong_count(n) > 1 || since.is_some_and(|s| s < idle) {
        return false;
    }
    *net = None;
    true
}

#[cfg(not(target_os = "android"))]
pub(crate) fn let_go_npu(_idle: std::time::Duration) -> bool {
    false
}

/// The stems model `route` loads from `dir`: m8w on the NPU where its part is on hand, HTDemucs otherwise.
#[cfg(any(target_os = "android", windows, target_os = "linux"))]
fn model_on(dir: &std::path::Path, route: Route) -> &'static str {
    #[cfg(target_os = "android")]
    if route == Route::Npu && dir.join(M8W_PART).is_file() {
        return "m8w";
    }
    let _ = (dir, route);
    "HTDemucs"
}

/// HTDemucs on this device's NPU, GPU or desktop runtime, once its parts are on hand and it loaded; None before,
/// where every route refused it, or once it failed (the stems then wait for the app or the system to change).
#[cfg(any(target_os = "android", windows, target_os = "linux"))]
pub(crate) fn demucs() -> Option<Arc<Demucs>> {
    use std::sync::atomic::Ordering::Relaxed;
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
        PARTS.get().filter(|d| !found(d).is_empty())?;
        *net = Some(State::Loading);
    }
    // Loaded off the lock: a slow or stuck chip holds back only itself, never a track's stems.
    let dir = PARTS.get()?.clone();
    let mut state = State::Refused;
    for route in found(&dir) {
        #[cfg(target_os = "android")]
        {
            let file = match route {
                Route::Gpu => GPU_PART,
                _ if dir.join(M8W_PART).is_file() => M8W_PART,
                _ => NPU_PART,
            };
            if let Some(why) = djsugar_infer::litert::given_up(&dir, file) {
                crate::note(&format!("stems: {} is passed over for HTDemucs: {why} (remembered)", route.name()));
                continue;
            }
        }
        #[cfg(target_os = "android")]
        if route == Route::Npu && NPU_FULL.load(Relaxed) {
            continue;
        }
        #[cfg(target_os = "android")]
        if let Some(why) = djsugar_infer::qnn::given_up().filter(|_| route == Route::Npu) {
            if !NPU_FULL.swap(true, Relaxed) {
                crate::note(&format!("stems: {why}, so the GPU makes the stems from now on"));
            }
            continue;
        }
        #[cfg(target_os = "android")]
        if route == Route::Gpu {
            let compiled = djsugar_infer::litert::compiled(&dir, GPU_PART);
            let (playing, charging) = (crate::background::playing(), crate::background::charging());
            // With the NPU full, the stems have no other way: compiling waits only for nothing playing.
            let minutes = !NPU_FULL.load(Relaxed);
            if let Some(why) = gpu_held(compiled, playing, minutes, charging) {
                // Asked with every stems job: said once, until the reason changes.
                if WAITED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).replace(why) != Some(why) {
                    crate::note(&format!(
                        "stems: HTDemucs waits for the GPU: {why}; the stems come once it is ready (once, some \
                         minutes)"
                    ));
                }
                state = State::Waiting;
                continue;
            }
            *WAITED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            if !compiled {
                crate::note("stems: getting HTDemucs ready on the GPU, once for this app and system (some minutes)");
            }
        }
        let model = model_on(&dir, route);
        crate::note(&format!("stems: loading {model} onto {}", route.name()));
        let began = std::time::Instant::now();
        let opened = match route {
            #[cfg(target_os = "android")]
            Route::Gpu => djsugar_infer::litert::Gpu::open(&dir, GPU_PART).map(|g| (Core::Gpu(g), GPU_PART)),
            #[cfg(target_os = "android")]
            Route::Npu => {
                djsugar_asr::npu::set_cool(crate::background::heat() >= crate::background::HOT);
                // Its 144 MB context does not fit beside the restorer's and Beat This!'s: idle ones go first.
                crate::npu::make_room(model);
                let m8w = dir.join(M8W_PART).is_file();
                let file = if m8w { M8W_PART } else { NPU_PART };
                let opened = crate::npu::open(model, || djsugar_asr::npu::Part::open(&dir, file));
                djsugar_asr::npu::take_loads().iter().for_each(|l| crate::note(&format!("npu: {l}")));
                // Only a full NPU sends the stems to the GPU; a restart is recovered from as HTDemucs opens.
                if opened.as_ref().is_err_and(|e| crate::npu::full(e)) && !NPU_FULL.swap(true, Relaxed) {
                    crate::note(&format!(
                        "stems: the NPU has no room for {model}, the GPU makes the stems from now on"
                    ));
                }
                opened.map(|p| if m8w { (Core::M8w(p), M8W_PART) } else { (Core::Npu(p), NPU_PART) })
            }
            #[cfg(any(windows, target_os = "linux"))]
            Route::Ort => open_ort(&dir).map(|(p, file)| (Core::Ort(p), file)),
            #[allow(unreachable_patterns)]
            _ => Err("not on this device".to_owned()),
        };
        match opened {
            Ok((core, file)) => {
                let ms = began.elapsed().as_millis();
                let chip = core.chip();
                crate::note(&format!("stems: {file} on {chip}, loaded in {ms} ms"));
                let on_disk = [dir.join(file), dir.join(file).with_extension("bin")];
                let _loaded = crate::held::Loaded::new(model, chip, crate::held::file_bytes(&on_disk));
                state = State::Ready(Arc::new(Demucs { core, failed: false.into(), _loaded }));
                break;
            }
            Err(e) => crate::note(&format!("stems: {} would not take {model}: {e}", route.name())),
        }
    }
    let ready = if let State::Ready(n) = &state { Some(n.clone()) } else { None };
    #[cfg(target_os = "android")]
    let state = if let State::Waiting = state { None } else { Some(state) };
    #[cfg(not(target_os = "android"))]
    let state = Some(state);
    *lock() = state;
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
#[cfg(any(target_os = "android", windows, target_os = "linux"))]
enum Core {
    #[cfg(target_os = "android")]
    Gpu(djsugar_infer::litert::Gpu),
    #[cfg(target_os = "android")]
    Npu(djsugar_asr::npu::Part),
    /// The m8w student on the NPU, its stems handed on as HTDemucs's waveform branch with a silent spectrum.
    #[cfg(target_os = "android")]
    M8w(djsugar_asr::npu::Part),
    #[cfg(any(windows, target_os = "linux"))]
    Ort(djsugar_infer::ortgpu::Part),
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
#[cfg_attr(not(any(target_os = "android", windows, target_os = "linux")), allow(dead_code))]
fn not_numbers(outs: &[Vec<f32>]) -> bool {
    !outs.iter().flatten().all(|x| x.is_finite())
}

#[cfg(any(target_os = "android", windows, target_os = "linux"))]
impl Core {
    /// The spectrum's masks and the waveform branch's stems for a piece of `n` frames, `steps` STFT columns.
    fn run(&self, mix: &[f32], spectrum: &[f32], n: usize, steps: usize) -> Result<Vec<Vec<f32>>, String> {
        let (mix_shape, mag_shape) = ([1, 2, n], [1, 4, htdemucs::BINS, steps]);
        match self {
            // In the export's order: mix, mag in; spec, wave out.
            #[cfg(target_os = "android")]
            Core::Gpu(g) => {
                let outs = g.run_all(&[(&[1, 2, GPU_MIX], &gpu_mix(mix, n, GPU_MIX)), (&mag_shape, spectrum)])?;
                let [spec, wave] = <[Vec<f32>; 2]>::try_from(outs).map_err(|o| format!("{} outputs", o.len()))?;
                Ok(vec![spec, pad_wave(wave, GPU_MIX, n)])
            }
            #[cfg(target_os = "android")]
            Core::Npu(p) => p.run_named(&[("mix", &mix_shape, mix), ("mag", &mag_shape, spectrum)]),
            #[cfg(target_os = "android")]
            Core::M8w(_) => Err("m8w runs on its own path".to_owned()),
            #[cfg(any(windows, target_os = "linux"))]
            Core::Ort(p) => p.run_named(&[("mix", &mix_shape, mix), ("mag", &mag_shape, spectrum)]),
        }
    }

    /// The phone's part it was loaded from.
    #[cfg(target_os = "android")]
    fn part(&self) -> &'static str {
        match self {
            Core::Gpu(_) => GPU_PART,
            Core::Npu(_) => NPU_PART,
            Core::M8w(_) => M8W_PART,
        }
    }

    /// Where it runs, for the log.
    fn chip(&self) -> &'static str {
        match self {
            #[cfg(target_os = "android")]
            Core::Gpu(_) => Route::Gpu.name(),
            #[cfg(target_os = "android")]
            Core::Npu(_) | Core::M8w(_) => Route::Npu.name(),
            #[cfg(any(windows, target_os = "linux"))]
            Core::Ort(p) => p.provider().name(),
        }
    }
}

/// The m8w student's network on the NPU, a piece tried once more where it fails, as HTDemucs's are.
#[cfg(target_os = "android")]
struct M8wNpu<'a> {
    part: &'a djsugar_asr::npu::Part,
    net: &'a Demucs,
}

#[cfg(target_os = "android")]
impl djsugar_separation::m8w::Masks for M8wNpu<'_> {
    fn masks(&self, x: &[f32]) -> Result<Vec<f32>, String> {
        use djsugar_separation::m8w::{FRAMES, WIDTH};
        let mut tries = 0;
        loop {
            crate::background::pause_while_away("stems");
            let away = crate::background::times_away();
            let got = self.part.run_named(&[("x", &[1, FRAMES, WIDTH], x)]);
            let why = match got.and_then(|mut o| o.pop().ok_or_else(|| "no output".to_owned())) {
                Ok(m) if m.iter().all(|v| v.is_finite()) => return Ok(m),
                Ok(_) => {
                    let why = "masks that are not numbers";
                    crate::note(&format!(
                        "stems: m8w gave {why}; it is not loaded again until the app or the system changes"
                    ));
                    if let Some(dir) = PARTS.get() {
                        djsugar_infer::litert::give_up(dir, M8W_PART, &format!("it gave {why}"));
                    }
                    self.net.failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    return Err(why.to_owned());
                }
                Err(why) => why,
            };
            if crate::background::try_piece_again(tries) {
                let gone = crate::background::times_away() != away;
                crate::note(&format!(
                    "stems: m8w failed a piece ({why}){}; trying it once more",
                    if gone { " as the app went to the background" } else { "" }
                ));
                tries += 1;
                continue;
            }
            crate::note(&format!("stems: m8w failed a piece twice: {why}"));
            self.net.failed.store(true, std::sync::atomic::Ordering::Relaxed);
            return Err(why);
        }
    }
}

/// This device's stems model over a track, as [`djsugar_separation::pieces::in_chunks`]: m8w on its own path where
/// it is the model, with no HTDemucs transform around it; HTDemucs otherwise.
pub(crate) fn stems_in_chunks(
    net: &Demucs,
    len: usize,
    read: impl Fn(usize, usize) -> [Vec<f32>; 2] + Sync,
    from: usize,
    chunk: usize,
    lead: usize,
    ready: impl FnMut(usize, Vec<[&[f32]; 2]>) -> bool,
) -> bool {
    #[cfg(target_os = "android")]
    if let Core::M8w(part) = &net.core {
        let m8w = djsugar_separation::m8w::M8w::new(M8wNpu { part, net });
        return djsugar_separation::pieces::in_chunks(&m8w, len, read, from, chunk, lead, ready);
    }
    htdemucs::separate_in_chunks(net, len, read, from, chunk, lead, ready)
}

pub(crate) struct Demucs {
    #[cfg(any(target_os = "android", windows, target_os = "linux"))]
    core: Core,
    #[cfg(any(target_os = "android", windows, target_os = "linux"))]
    _loaded: crate::held::Loaded,
    /// Set once a piece failed: the track's stems stop there, and HTDemucs is not loaded again this run.
    failed: std::sync::atomic::AtomicBool,
}

impl Demucs {
    /// The model it is, for the log.
    fn model(&self) -> &'static str {
        #[cfg(target_os = "android")]
        if matches!(self.core, Core::M8w(_)) {
            return "m8w";
        }
        "HTDemucs"
    }

    /// Where it runs, for the log.
    #[cfg(any(target_os = "android", windows, target_os = "linux"))]
    fn chip(&self) -> &'static str {
        self.core.chip()
    }

    #[cfg(not(any(target_os = "android", windows, target_os = "linux")))]
    fn chip(&self) -> &'static str {
        "nothing"
    }
}

impl htdemucs::Network for Demucs {
    /// m8w gives its stems as waveforms: HTDemucs's spectrum and its inverse are not made around it.
    #[cfg(target_os = "android")]
    fn waveform_only(&self) -> bool {
        matches!(self.core, Core::M8w(_))
    }

    #[cfg(any(target_os = "android", windows, target_os = "linux"))]
    fn run(&self, mix: &[f32], spectrum: &[f32]) -> Option<(Vec<f32>, Vec<f32>)> {
        use htdemucs::{Transform, SEGMENT};
        let n = mix.len() / 2;
        if n != SEGMENT {
            return None;
        }
        let steps = Transform::steps(n);
        let chip = self.core.chip();
        let mut tries = 0;
        loop {
            crate::background::pause_while_away("stems");
            let away = crate::background::times_away();
            let got = self.core.run(mix, spectrum, n, steps);
            match got {
                Ok(outs) if outs.len() == 2 && not_numbers(&outs) => {
                    let why = "stems that are not numbers";
                    crate::note(&format!(
                        "stems: {chip} failed a piece ({why}); it is not loaded again until the app or the system \
                         changes"
                    ));
                    #[cfg(target_os = "android")]
                    if let Some(dir) = PARTS.get() {
                        djsugar_infer::litert::give_up(dir, self.core.part(), &format!("it gave {why}"));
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
                    crate::note(&format!("stems: {chip} failed a piece twice: {why}"));
                    self.failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    return None;
                }
            }
        }
    }

    #[cfg(not(any(target_os = "android", windows, target_os = "linux")))]
    fn run(&self, _: &[f32], _: &[f32]) -> Option<(Vec<f32>, Vec<f32>)> {
        None
    }
}

/// Apple's devices have no HTDemucs part yet: their stems wait.
#[cfg(not(any(target_os = "android", windows, target_os = "linux")))]
pub(crate) fn demucs() -> Option<Arc<Demucs>> {
    None
}

/// Loads this device's stems model (m8w or HTDemucs) ahead of the first stems job (see [`crate::preload`]): true
/// once loaded. It goes again unused as before.
pub(crate) fn load_ahead() -> bool {
    let Some(net) = demucs() else { return false };
    crate::note(&format!("stems: their model loaded ahead on {}", net.chip()));
    true
}

/// HTDemucs once it is ready, looked for every few seconds while `keep_going`; the wait is told once.
fn wait_for_demucs(keep_going: &dyn Fn() -> bool) -> Option<Arc<Demucs>> {
    let mut told = false;
    loop {
        if let Some(net) = demucs() {
            return Some(net);
        }
        if !told {
            crate::note("stems wait for their model: HTDemucs's parts are not on hand or would not load yet");
            told = true;
        }
        for _ in 0..40 {
            if !keep_going() {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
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
            let back: Option<Vec<[Vec<f32>; 2]>> = (0..htdemucs::SOURCES.len())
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

/// Separates the decoded `audio` with HTDemucs and gives it the stems, which play at once: the stretch around frame
/// `from` is separated first, and the original plays wherever the stems aren't there yet. Waits for HTDemucs while
/// its parts aren't on hand. Does nothing if the audio has stems already. Stops when `keep_going` turns false.
pub fn separate_fast(audio: &Audio, from: usize, keep_going: impl Fn() -> bool) -> Result<(), String> {
    if audio.stems().is_some() || audio.is_empty() {
        return Ok(());
    }
    let Some(net) = wait_for_demucs(&keep_going) else { return Ok(()) };
    // On a phone each piece waits its turn behind a song's beats and words; HTDemucs warms the chip they share.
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
    // The model reads the song a stretch at a time from its chunks, never as a copy of the whole.
    let len = audio.decoded();
    let read = |s: usize, e: usize| audio.channels(s, e - s);
    let model_rate = djsugar_separation::SAMPLE_RATE;
    // Our stems for `n` frames from `lead` on, in HTDemucs's order, which is ours.
    let frames = |parts: &[[&[f32]; 2]], lead: usize| -> Box<[StemFrame]> {
        let n = parts[0][0].len();
        (lead..n).map(|i| std::array::from_fn(|s| [parts[s][0][i], parts[s][1][i]].map(to_i16))).collect()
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
    let complete = if rate == model_rate {
        stems_in_chunks(&net, len, read, from, CHUNK, CHUNK_LEAD, |k, parts| {
            let lead = (k * CHUNK).min(CHUNK_LEAD);
            fill(k, frames(&parts, lead)) && keep_going()
        })
    } else {
        // Each chunk of ours brought back as soon as the pieces under it are done.
        let ready =
            |k: usize, parts: Vec<[&[f32]; 2]>| fill(k, frames(&parts, (k * CHUNK).min(CHUNK_LEAD))) && keep_going();
        at_rate(&read, len, rate, from, ready, |len, read, start, fine, back| {
            stems_in_chunks(&net, len, read, start, fine, 0, back)
        })
    };
    if complete {
        stems.finish();
        crate::note(&format!(
            "stems: {} on {} at {model_rate} Hz from {rate} Hz, the first chunk in {} ms, {:.1} s for {:.0} s \
             of sound",
            net.model(),
            net.chip(),
            first.get().unwrap_or_default().as_millis(),
            began.elapsed().as_secs_f32(),
            audio.len() as f32 / rate as f32
        ));
    }
    if net.failed.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(format!("{} on {} failed; the rest of the track plays as it is", net.model(), net.chip()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
            back(j, (0..htdemucs::SOURCES.len()).map(|_| [&l[..], &r[..]]).collect())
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
        assert!(routes(false, false).is_empty(), "the stems wait, then");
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
        let mut want = djsugar_separation::resample(&whole[3][0], model_rate, rate).unwrap();
        want.resize(len, 0.0);
        let mut got = vec![0.0f32; len];
        let mut seen = 0;
        let done = at_rate(
            &|s, e| [native[s..e].to_vec(), native[s..e].to_vec()],
            len,
            rate,
            3 * CHUNK + 999,
            |k, parts| {
                let lead = (k * CHUNK).min(CHUNK_LEAD);
                got[k * CHUNK..k * CHUNK + parts[3][0].len() - lead].copy_from_slice(&parts[3][0][lead..]);
                seen += 1;
                true
            },
            |len, read, start, fine, back| htdemucs::separate_in_chunks(&Vocals, len, read, start, fine, 0, back),
        );
        assert!(done);
        assert_eq!(seen, len.div_ceil(CHUNK));
        let err = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 1e-4, "{err}");
    }
}
