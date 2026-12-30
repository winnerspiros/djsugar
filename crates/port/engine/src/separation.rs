//! Stem separation inside DJ Sugar (`crates/separation`), without Python: m8w whenever a track loads, on the
//! phone's NPU or GPU or through ONNX Runtime on a desktop, from where the DJ will play. Until its parts are on hand
//! the stems wait for them. Stems already in the cache (separated earlier) take over once decoded.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use djsugar_separation::m8w::{M8w, Masks};
use djsugar_separation::pieces::SOURCES;

use crate::stems::{CHUNK, Quality, StemFrame, Stems, default_info, to_i16};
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

/// 2 GB on desktop, 500 MB on phones: a 4-minute song's four stems take about [`KeepAs::mb_per_song`].
pub const DEFAULT_CACHE_LIMIT: u64 =
    if cfg!(any(target_os = "android", target_os = "ios")) { 500 << 20 } else { 2 << 30 };

/// Sets whether tracks loaded from now on get stems at once.
pub fn set_on_load(on: bool) {
    ON_LOAD.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether tracks get stems when they load.
pub fn on_load() -> bool {
    ON_LOAD.load(std::sync::atomic::Ordering::Relaxed)
}

/// Decks whose song was asked for stems with stems on load off, a bit each: a Flow plan that plays them.
static ASKED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The span a plan asked of each deck's song, seconds from and to as f32 bits; 0 for the whole song.
static SPANS: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// Starts the stems of the song on `deck` now, as if they were made on load.
pub fn ask(deck: usize) {
    if let Some(s) = SPANS.get(deck) {
        s.store(0, std::sync::atomic::Ordering::Relaxed);
    }
    ASKED.fetch_or(1 << deck.min(31), std::sync::atomic::Ordering::Relaxed);
}

/// Starts the stems of the song on `deck` over `from..to` seconds only: a mix plays them there and nowhere else.
pub fn ask_span(deck: usize, from: f64, to: f64) {
    let Some(s) = SPANS.get(deck) else { return ask(deck) };
    let bits = u64::from((from.max(0.0) as f32).to_bits()) << 32 | u64::from((to.max(from + 1.0) as f32).to_bits());
    s.store(bits, std::sync::atomic::Ordering::Relaxed);
    ASKED.fetch_or(1 << deck.min(31), std::sync::atomic::Ordering::Relaxed);
}

/// The span asked of `deck`'s song in seconds, None for all of it. Stems on load make the rest of the song after
/// it: a plan arming them voided its spans, and A was separated whole while B's 10 s never came.
pub(crate) fn span(deck: usize) -> Option<(f64, f64)> {
    let bits = SPANS.get(deck)?.load(std::sync::atomic::Ordering::Relaxed);
    let f = |b: u64| f64::from(f32::from_bits(b as u32));
    (bits != 0).then(|| (f(bits >> 32), f(bits)))
}

/// Whether a whole-song job on `deck` stops for a span asked that its stems do not cover yet.
fn span_waits(deck: Option<usize>, audio: &Audio, until: Option<usize>) -> bool {
    let Some((a, b)) = deck.and_then(span).filter(|_| until.is_none()) else { return false };
    let at = |s: f64| ((s * f64::from(audio.sample_rate)) as usize).min(audio.len());
    audio.stems().is_none_or(|s| !s.covers(at(a), at(b)))
}

/// Whether heat holds `deck`'s stems: never a planned mix's span, as held at heat 2-3 the mix went in without.
fn heat_holds(deck: Option<usize>, held: bool) -> bool {
    held && !deck.is_some_and(|d| span(d).is_some())
}

/// Waits while stems are held for the heat (`held`), a second at a time: false when the job is to stop. A mix's
/// span asked for `deck` meanwhile ends the wait: waiting on the heat alone, a job paused before its plan came
/// slept through the span asked for it ("stems not made in time", the mix played without).
fn wait_out_heat(deck: Option<usize>, held: impl Fn() -> bool, keep_going: &impl Fn() -> bool) -> bool {
    while heat_holds(deck, held()) {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if !keep_going() {
            return false;
        }
    }
    true
}

/// Whether the song on `deck` is to get stems: asked, or stems on load.
pub(crate) fn asked(deck: usize) -> bool {
    on_load() || ASKED.load(std::sync::atomic::Ordering::Relaxed) & (1 << deck.min(31)) != 0
}

/// A new song on `deck` is not asked for until a plan asks again.
pub(crate) fn unask(deck: usize) {
    if let Some(s) = SPANS.get(deck) {
        s.store(0, std::sync::atomic::Ordering::Relaxed);
    }
    ASKED.fetch_and(!(1 << deck.min(31)), std::sync::atomic::Ordering::Relaxed);
    FAILED.fetch_and(!(1 << deck.min(31)), std::sync::atomic::Ordering::Relaxed);
}

/// Decks whose song's stems could not be made, a bit each, until the deck loads another.
static FAILED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The stems of the song on `deck` could not be made.
pub(crate) fn fail(deck: usize) {
    FAILED.fetch_or(1 << deck.min(31), std::sync::atomic::Ordering::Relaxed);
}

/// Whether the stems of the song on `deck` could not be made, so waiting for them is in vain.
pub fn failed(deck: usize) -> bool {
    FAILED.load(std::sync::atomic::Ordering::Relaxed) & (1 << deck.min(31)) != 0
}

/// Seconds of sound the last whole song was separated in a second, its waits for heat counted; 0 before one.
static PACE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How fast stems are made here, as last measured; None before a song was separated.
pub fn pace() -> Option<f32> {
    let v = f32::from_bits(PACE.load(std::sync::atomic::Ordering::Relaxed));
    (v > 0.0).then_some(v)
}

/// How separated stems are kept on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeepAs {
    /// Opus at about 112 kbps.
    Small,
    /// Opus at about 192 kbps, which people cannot tell from the stems as made.
    High,
    /// 16-bit FLAC.
    Lossless,
}

impl KeepAs {
    pub const ALL: [KeepAs; 3] = [KeepAs::Small, KeepAs::High, KeepAs::Lossless];

    /// The Opus bitrate, or none for FLAC.
    pub fn bitrate(self) -> Option<u32> {
        match self {
            KeepAs::Small => Some(112_000),
            KeepAs::High => Some(192_000),
            KeepAs::Lossless => None,
        }
    }

    /// About the megabytes a 4-minute song's four stems take: Opus at its rate, FLAC as measured.
    pub fn mb_per_song(self) -> u32 {
        match self {
            KeepAs::Small => 13,
            KeepAs::High => 22,
            KeepAs::Lossless => 90,
        }
    }
}

/// 0 keeps no stems on disk, else 1 + the [`KeepAs`] index.
static KEEP: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(if cfg!(any(target_os = "android", target_os = "ios")) { 1 } else { 2 });

/// Sets how stems separated from now on are kept: none keeps them only while their song is loaded.
pub fn set_keep(keep: Option<KeepAs>) {
    let v = keep.map_or(0, |k| 1 + KeepAs::ALL.iter().position(|&a| a == k).unwrap_or(0) as u8);
    KEEP.store(v, std::sync::atomic::Ordering::Relaxed);
}

/// How stems separated now are kept, if they are.
pub fn keep() -> Option<KeepAs> {
    let v = KEEP.load(std::sync::atomic::Ordering::Relaxed);
    KeepAs::ALL.get(usize::from(v).checked_sub(1)?).copied()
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

/// Where the stems model's parts are, once the app has them: the phone's NPU and GPU download, or a desktop's.
static PARTS: OnceLock<PathBuf> = OnceLock::new();

/// m8w for LiteRT's GPU delegate.
pub const GPU_PART: &str = "m8w.tflite";
/// m8w compiled for the NPU.
pub const NPU_PART: &str = "m8w.onnx";
/// m8w for ONNX Runtime on a desktop, in full floats for every provider.
pub const DESKTOP_PART: &str = "m8w.onnx";
/// m8w for Core ML on Apple's devices: an fp16 ML program, compiled, for the Neural Engine where there is one.
pub const APPLE_PART: &str = "m8w.mlmodelc";

/// Where a model is tried, in turn: the NPU part first, its answers proven on the phone, then the GPU (whose Beat
/// This! gave logits that were not numbers on a Snapdragon 8 Gen 2). The stems wait where neither is on hand.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn routes(gpu: bool, npu: bool) -> Vec<Route> {
    [(Route::Npu, npu), (Route::Gpu, gpu)].into_iter().filter_map(|(r, on)| on.then_some(r)).collect()
}

/// Why a model may not be loaded onto the GPU now, if it may not. Compiling its programs keeps the GPU the screen is
/// drawn with busy (frames of 100-560 ms for 12 s), so it never starts while a song plays; the stems' takes minutes,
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
    #[cfg(target_vendor = "apple")]
    CoreMl,
}

impl Route {
    /// Only systems with an m8w route name one.
    #[cfg(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple"))]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Route::Gpu => "the GPU",
            Route::Npu => "the NPU",
            #[cfg(any(windows, target_os = "linux"))]
            Route::Ort => "ONNX Runtime",
            #[cfg(target_vendor = "apple")]
            Route::CoreMl => "Core ML",
        }
    }
}

/// Runs m8w on the GPU or the NPU, with what is in `dir`, from the next track on.
pub fn set_npu(dir: PathBuf) {
    // The NPU side finds its half of QNN here.
    // SAFETY: set before QNN loads, and QNN is the only C code that reads this variable;
    // Rust readers go through std's lock.
    unsafe { std::env::set_var("ADSP_LIBRARY_PATH", &dir) };
    // The GPU's compiled programs: the first load compiles them, for seconds; later loads read them back.
    #[cfg(target_os = "android")]
    if let Some(cache) = crate::cache::cache_dir() {
        djsugar_infer::litert::set_cache(cache.join("gpu"));
    }
    set_parts(dir);
}

/// Runs m8w through ONNX Runtime with what is in `dir` (its runtime and [`DESKTOP_PART`]s), from the next track.
pub fn set_desktop(dir: PathBuf) {
    set_parts(dir);
}

/// Runs m8w through Core ML with the [`APPLE_PART`] in `dir`, from the next track.
pub fn set_apple(dir: PathBuf) {
    set_parts(dir);
}

fn set_parts(dir: PathBuf) {
    let _ = PARTS.set(dir);
    // Loaded when a stems job first asks, not now: held from launch it kept 145 MB for a session that may make no
    // stems at all.
    crate::note("stems: m8w's parts are here");
}

/// How long loaded m8w waits for the next stems job before letting its memory go.
#[cfg_attr(not(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple")), allow(dead_code))]
const KEPT: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether m8w, last used `idle` ago and held elsewhere by `users` jobs, should let its memory go now.
#[cfg_attr(not(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple")), allow(dead_code))]
fn let_net_go(idle: std::time::Duration, users: usize) -> bool {
    users == 0 && idle >= KEPT
}

/// The routes whose m8w parts are in `dir`, in the order they are tried.
#[cfg(target_os = "android")]
fn found(dir: &Path) -> Vec<Route> {
    routes(dir.join(GPU_PART).is_file(), dir.join(NPU_PART).is_file())
}

#[cfg(any(windows, target_os = "linux"))]
fn found(dir: &Path) -> Vec<Route> {
    if dir.join(DESKTOP_PART).is_file() { vec![Route::Ort] } else { Vec::new() }
}

#[cfg(target_vendor = "apple")]
fn found(dir: &Path) -> Vec<Route> {
    if dir.join(APPLE_PART).is_dir() { vec![Route::CoreMl] } else { Vec::new() }
}

/// m8w through ONNX Runtime on the first provider of this desktop that takes it.
#[cfg(any(windows, target_os = "linux"))]
fn open_ort(dir: &Path) -> Result<(djsugar_infer::ortgpu::Part, &'static str), String> {
    let providers = djsugar_infer::ortgpu::providers(dir);
    djsugar_infer::ortgpu::Part::open(dir, DESKTOP_PART, &providers).map(|p| (p, DESKTOP_PART))
}

/// None until m8w is asked for with its parts on hand; then loading, loaded or refused.
#[cfg(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple"))]
enum State {
    Loading,
    Ready(Arc<Net>),
    Refused,
    /// The GPU's compile was put off: asked again with the next stems job.
    #[cfg(target_os = "android")]
    Waiting,
}
#[cfg(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple"))]
static NET: Mutex<Option<State>> = Mutex::new(None);
#[cfg(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple"))]
static USED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Why m8w last waited for the GPU, so the wait is logged once rather than with every stems job.
#[cfg(target_os = "android")]
static WAITED: Mutex<Option<&'static str>> = Mutex::new(None);

/// Set once m8w failed to load on the NPU with every idle context let go: the GPU makes the stems this run.
#[cfg(target_os = "android")]
static NPU_FULL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Lets m8w's NPU context go if no stems job holds it and none ran for `idle`: true if it did.
#[cfg(target_os = "android")]
pub(crate) fn let_go_npu(idle: std::time::Duration) -> bool {
    let mut net = NET.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(State::Ready(n)) = &*net else { return false };
    let since = USED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).map(|t| t.elapsed());
    if !matches!(n.core, Core::Npu(_)) || Arc::strong_count(n) > 1 || since.is_some_and(|s| s < idle) {
        return false;
    }
    *net = None;
    true
}

#[cfg(not(target_os = "android"))]
pub(crate) fn let_go_npu(_idle: std::time::Duration) -> bool {
    false
}

/// m8w on this device's NPU, GPU or desktop runtime, once its parts are on hand and it loaded; None before,
/// where every route refused it, or once it failed (the stems then wait for the app or the system to change).
#[cfg(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple"))]
pub(crate) fn net() -> Option<Arc<Net>> {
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
            let file = if route == Route::Gpu { GPU_PART } else { NPU_PART };
            if let Some(why) = djsugar_infer::litert::given_up(&dir, file) {
                crate::note(&format!("stems: {} is passed over for m8w: {why} (remembered)", route.name()));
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
                        "stems: m8w waits for the GPU: {why}; the stems come once it is ready (once, some \
                         minutes)"
                    ));
                }
                state = State::Waiting;
                continue;
            }
            *WAITED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            if !compiled {
                crate::note("stems: getting m8w ready on the GPU, once for this app and system (some minutes)");
            }
        }
        crate::note(&format!("stems: loading m8w onto {}", route.name()));
        let began = std::time::Instant::now();
        let opened = match route {
            #[cfg(target_os = "android")]
            Route::Gpu => djsugar_infer::litert::Gpu::open(&dir, GPU_PART).map(|g| (Core::Gpu(g), GPU_PART)),
            #[cfg(target_os = "android")]
            Route::Npu => {
                djsugar_infer::qnn::set_heat(crate::background::heat());
                // Beat This! and the CTC aligner stay: each fits beside m8w on an S23U, and letting the aligner go
                // had it loaded again (217 MB, 0.5-1.3 s on the NPU) within a second, 20 times in 2.6 h. Idle others
                // go first; a full NPU still makes room with them as m8w opens.
                crate::npu::make_room("m8w", &["Beat This!", crate::npu::CTC]);
                let opened = crate::npu::open("m8w", || djsugar_asr::npu::Part::open(&dir, NPU_PART));
                djsugar_asr::npu::take_loads().iter().for_each(|l| crate::note(&format!("npu: {l}")));
                // Only a full NPU sends the stems to the GPU; a restart is recovered from as m8w opens.
                if opened.as_ref().is_err_and(|e| crate::npu::full(e)) && !NPU_FULL.swap(true, Relaxed) {
                    crate::note("stems: the NPU has no room for m8w, the GPU makes the stems from now on");
                }
                opened.map(|p| (Core::Npu(p), NPU_PART))
            }
            #[cfg(any(windows, target_os = "linux"))]
            Route::Ort => open_ort(&dir).map(|(p, file)| (Core::Ort(p), file)),
            #[cfg(target_vendor = "apple")]
            Route::CoreMl => {
                djsugar_infer::coreml::Model::open(&dir.join(APPLE_PART), djsugar_infer::coreml::Units::All)
                    .map(|m| (Core::CoreMl(m), APPLE_PART))
            }
            #[allow(unreachable_patterns)]
            _ => Err("not on this device".to_owned()),
        };
        match opened {
            Ok((core, file)) => {
                let ms = began.elapsed().as_millis();
                let chip = core.chip();
                crate::note(&format!("stems: {file} on {chip}, loaded in {ms} ms"));
                let on_disk = [dir.join(file), dir.join(file).with_extension("bin")];
                let _loaded = crate::held::Loaded::new("m8w", chip, crate::held::file_bytes(&on_disk));
                state = State::Ready(Arc::new(Net { core, failed: false.into(), _loaded }));
                break;
            }
            Err(e) => crate::note(&format!("stems: {} would not take m8w: {e}", route.name())),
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
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(5));
                let idle = USED
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .map_or(std::time::Duration::ZERO, |t| t.elapsed());
                let mut net = lock();
                let Some(State::Ready(n)) = &*net else { return };
                if let_net_go(idle, Arc::strong_count(n) - 1) {
                    *net = None;
                    crate::note(&format!("stems: m8w let go after {} s with no stems job", idle.as_secs()));
                    return;
                }
            }
        });
    }
    ready
}

/// m8w loaded on one chip.
#[cfg(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple"))]
enum Core {
    #[cfg(target_os = "android")]
    Gpu(djsugar_infer::litert::Gpu),
    #[cfg(target_os = "android")]
    Npu(djsugar_asr::npu::Part),
    #[cfg(any(windows, target_os = "linux"))]
    Ort(djsugar_infer::ortgpu::Part),
    #[cfg(target_vendor = "apple")]
    CoreMl(djsugar_infer::coreml::Model),
}

#[cfg(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple"))]
impl Core {
    /// The masks for one piece's spectrogram.
    fn masks(&self, x: &[f32]) -> Result<Vec<f32>, String> {
        let shape = [1, djsugar_separation::m8w::FRAMES, djsugar_separation::m8w::WIDTH];
        let outs = match self {
            #[cfg(target_os = "android")]
            Core::Gpu(g) => g.run_all(&[(&shape, x)])?,
            #[cfg(target_os = "android")]
            Core::Npu(p) => p.run_named(&[("x", &shape, x)])?,
            #[cfg(any(windows, target_os = "linux"))]
            Core::Ort(p) => p.run_named(&[("x", &shape, x)])?,
            #[cfg(target_vendor = "apple")]
            Core::CoreMl(m) => djsugar_infer::Session::run(m, &[(&shape, x)])?,
        };
        outs.into_iter().next().ok_or_else(|| "no output".to_owned())
    }

    /// The phone's part it was loaded from.
    #[cfg(target_os = "android")]
    fn part(&self) -> &'static str {
        match self {
            Core::Gpu(_) => GPU_PART,
            Core::Npu(_) => NPU_PART,
        }
    }

    /// Where it runs, for the log.
    fn chip(&self) -> &'static str {
        match self {
            #[cfg(target_os = "android")]
            Core::Gpu(_) => Route::Gpu.name(),
            #[cfg(target_os = "android")]
            Core::Npu(_) => Route::Npu.name(),
            #[cfg(any(windows, target_os = "linux"))]
            Core::Ort(p) => p.provider().name(),
            #[cfg(target_vendor = "apple")]
            Core::CoreMl(_) => Route::CoreMl.name(),
        }
    }
}

/// m8w loaded, for the stems of every track while it is kept.
pub(crate) struct Net {
    #[cfg(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple"))]
    core: Core,
    #[cfg(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple"))]
    _loaded: crate::held::Loaded,
    /// Set once a piece failed: the track's stems stop there, and m8w is not loaded again this run.
    failed: std::sync::atomic::AtomicBool,
}

impl Net {
    /// Where it runs, for the log.
    #[cfg(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple"))]
    fn chip(&self) -> &'static str {
        self.core.chip()
    }

    #[cfg(not(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple")))]
    fn chip(&self) -> &'static str {
        "nothing"
    }
}

/// A piece tried once more where it fails; masks that are not numbers give m8w up on this chip for good.
impl Masks for Net {
    #[cfg(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple"))]
    fn masks(&self, x: &[f32]) -> Result<Vec<f32>, String> {
        let chip = self.chip();
        let mut tries = 0;
        loop {
            crate::background::pause_while_away("stems");
            let away = crate::background::times_away();
            let why = match self.core.masks(x) {
                Ok(m) if m.iter().all(|v| v.is_finite()) => {
                    if tries > 0 {
                        crate::note(&format!("stems: {chip} took the piece on its second try"));
                    }
                    return Ok(m);
                }
                Ok(_) => {
                    let why = "masks that are not numbers";
                    crate::note(&format!("stems: m8w on {chip} gave {why}; not loaded again until the system changes"));
                    #[cfg(target_os = "android")]
                    if let Some(dir) = PARTS.get() {
                        djsugar_infer::litert::give_up(dir, self.core.part(), &format!("it gave {why}"));
                    }
                    self.failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    return Err(why.to_owned());
                }
                Err(why) => why,
            };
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
            return Err(why);
        }
    }

    #[cfg(not(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple")))]
    fn masks(&self, _: &[f32]) -> Result<Vec<f32>, String> {
        Err("no stems model on this device".to_owned())
    }
}

/// m8w over a track, as [`djsugar_separation::pieces::in_chunks`].
pub(crate) fn stems_in_chunks(
    net: &Net,
    len: usize,
    read: impl Fn(usize, usize) -> [Vec<f32>; 2] + Sync,
    from: usize,
    chunk: usize,
    lead: usize,
    ready: impl FnMut(usize, Vec<[&[f32]; 2]>) -> bool,
) -> bool {
    djsugar_separation::pieces::in_chunks(&M8w::new(net), len, read, from, chunk, lead, ready)
}

/// A system with no m8w part: its stems wait.
#[cfg(not(any(target_os = "android", windows, target_os = "linux", target_vendor = "apple")))]
pub(crate) fn net() -> Option<Arc<Net>> {
    None
}

/// Loads m8w ahead of the first stems job (see [`crate::preload`]): true once loaded. It goes again unused as before.
pub(crate) fn load_ahead() -> bool {
    let Some(net) = net() else { return false };
    crate::note(&format!("stems: m8w loaded ahead on {}", net.chip()));
    true
}

/// m8w once it is ready, looked for every few seconds while `keep_going`; the wait is told once.
fn wait_for_net(keep_going: &dyn Fn() -> bool) -> Option<Arc<Net>> {
    let mut told = false;
    loop {
        if let Some(net) = net() {
            return Some(net);
        }
        if !told {
            crate::note("stems wait for their model: m8w's parts are not on hand or would not load yet");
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
            let back: Option<Vec<[Vec<f32>; 2]>> = (0..SOURCES.len())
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

/// [`Resampler`] over a stream fed piece by piece, to the very values of resampling it whole: each block is run
/// with enough of the sound either side that the filters never reach past what they would see in the whole.
pub(crate) struct StreamResampler {
    r: Resampler,
    /// Input from index `offset` on, not yet behind the next block's context.
    buf: Vec<f32>,
    offset: usize,
    /// Where the next block starts in the input.
    next: usize,
    ctx: usize,
    block: usize,
    padded: Vec<f32>,
    out: Vec<f32>,
}

impl StreamResampler {
    pub(crate) fn new(from: u32, to: u32) -> Self {
        let r = Resampler::new(from, to);
        let ctx = (r.kernel_len / r.orig + 2) * r.orig;
        let block = (16_384 / r.orig + 1) * r.orig;
        StreamResampler { r, buf: Vec::new(), offset: 0, next: 0, ctx, block, padded: Vec::new(), out: Vec::new() }
    }

    /// Takes `x` in and adds what can be had of the output to `out`.
    pub(crate) fn push(&mut self, x: &[f32], out: &mut Vec<f32>) {
        if self.r.orig == self.r.new {
            out.extend_from_slice(x);
            return;
        }
        self.buf.extend_from_slice(x);
        while self.offset + self.buf.len() >= self.next + self.block + self.ctx {
            self.run(self.next + self.block + self.ctx, self.block, out);
        }
    }

    /// The output that is left once the input has ended.
    pub(crate) fn finish(&mut self, out: &mut Vec<f32>) {
        if self.r.orig != self.r.new {
            let end = self.offset + self.buf.len();
            self.run(end, usize::MAX, out);
        }
    }

    fn run(&mut self, end: usize, block: usize, out: &mut Vec<f32>) {
        let lead = self.ctx.min(self.next);
        let from = self.next - lead - self.offset;
        let (orig, new) = (self.r.orig, self.r.new);
        self.r.run_into(&self.buf[from..end - self.offset], &mut self.padded, &mut self.out);
        let skip = lead / orig * new;
        let take = if block == usize::MAX { self.out.len() } else { skip + block / orig * new };
        out.extend_from_slice(&self.out[skip.min(self.out.len())..take.min(self.out.len())]);
        if block == usize::MAX {
            self.buf.clear();
            return;
        }
        self.next += block;
        let keep_from = self.next - self.ctx.min(self.next);
        self.buf.drain(..keep_from - self.offset);
        self.offset = keep_from;
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Separates the decoded `audio` with m8w and gives it the stems, which play at once: the stretch around frame
/// `from` is separated first, and the original plays wherever the stems aren't there yet. Waits for m8w while
/// its parts aren't on hand. Does nothing if the audio has stems already. Stops when `keep_going` turns false.
pub fn separate_fast(audio: &Audio, from: usize, keep_going: impl Fn() -> bool) -> Result<(), String> {
    separate_with(audio, from, None, None, keep_going)
}

/// As [`separate_fast`], for the song on `deck`: the song Flow mixes into next is waited on as the DJ view's is.
/// With `until`, only frames `from..until` are made, into the stems already begun if any.
pub fn separate_deck(
    deck: usize,
    audio: &Audio,
    from: usize,
    until: Option<usize>,
    keep_going: impl Fn() -> bool,
) -> Result<(), String> {
    separate_with(audio, from, until, Some(deck), keep_going)
}

fn separate_with(
    audio: &Audio,
    from: usize,
    until: Option<usize>,
    deck: Option<usize>,
    keep_going: impl Fn() -> bool,
) -> Result<(), String> {
    // Stems begun over a mix's span are gone on with; any others are left as they are.
    let begun = audio.stems().filter(|s| s.is_separated() && !s.is_complete()).cloned();
    if (audio.stems().is_some() && begun.is_none()) || audio.is_empty() {
        return Ok(());
    }
    if until.is_some_and(|u| begun.as_ref().is_some_and(|s| s.covers(from, u))) {
        return Ok(());
    }
    let Some(net) = wait_for_net(&keep_going) else { return Ok(()) };
    // On a phone each piece waits its turn behind a song's beats and words; m8w warms the chip they share.
    let take = || crate::background::turn(crate::background::Work::Stems);
    let turn = std::cell::RefCell::new(take());
    // Paced to the heat between pieces; in the DJ view the owner waits for them, so they are only slowed.
    let pace = std::cell::RefCell::new(crate::background::Pace::new("stems"));
    let keep_going = || {
        // The NPU refuses work while the app is in the background: the pieces wait for it to come back.
        crate::background::pause_while_away("stems");
        if span_waits(deck, audio, until) {
            return false;
        }
        // In the DJ view the owner waits on them: no rests, and the turn is kept but for a song's beats. So does
        // the song Flow mixes into next: paced as work nobody waits for, held at heat 3, its mixes went in without.
        let urgent = !crate::background::player() || deck.is_some_and(crate::background::mixes_into);
        // Hot, with a mix coming: the turn goes to the next song's beats until the mix has them or starts.
        if crate::background::yield_to_mix() {
            crate::note("stems stand aside: a mix within a minute at heat level 3");
            drop(turn.take());
            while crate::background::yield_to_mix() {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if !keep_going() {
                    return false;
                }
            }
            turn.replace(take());
        }
        if heat_holds(deck, crate::background::stems_held_for_heat()) {
            let began = std::time::Instant::now();
            crate::note(&format!("stems paused at heat level {}: no mix within a minute", crate::background::heat()));
            drop(turn.take());
            if !wait_out_heat(deck, crate::background::stems_held_for_heat, &keep_going) {
                return false;
            }
            crate::note(&format!("stems go on after {} s paused for heat", began.elapsed().as_secs()));
            turn.replace(take());
        }
        pace.borrow_mut().set_urgent(urgent);
        // The turn is handed on only to a song's beats waiting, at once even mid-rest: kept across rests and
        // mix pauses, beats waited 66 s behind stems. Handed on every piece, lyric checks churned it.
        let handed = std::cell::Cell::new(false);
        let rest_wanted = || {
            if !handed.get() && crate::background::give_way(crate::background::Work::Stems) {
                drop(turn.take());
                handed.set(true);
            }
            keep_going()
        };
        if !pace.borrow_mut().between(urgent, rest_wanted) {
            return false;
        }
        if handed.get() || crate::background::give_way(crate::background::Work::Stems) {
            drop(turn.take());
            turn.replace(take());
        }
        // Standing aside for the next song's stems, the cores go too: kept, its span waited 68 s behind these.
        if deck.is_some_and(crate::loader::stems_wanted_elsewhere) {
            drop(turn.take());
            let go = keep_going();
            turn.replace(take());
            return go;
        }
        keep_going()
    };
    let rate = audio.sample_rate;
    let stems = match begun {
        Some(s) => s,
        None => {
            let s = Arc::new(Stems::separated(default_info(), rate, audio.len(), Quality::Fast));
            if !audio.set_stems(s.clone()) {
                return Ok(());
            }
            s
        }
    };
    let had = stems.decoded();
    // The model reads the song a stretch at a time from its chunks, never as a copy of the whole.
    let len = audio.decoded();
    let read = |s: usize, e: usize| audio.channels(s, e - s);
    let model_rate = djsugar_separation::SAMPLE_RATE;
    // Our stems for `n` frames from `lead` on, in m8w's order, which is ours.
    let frames = |parts: &[[&[f32]; 2]], lead: usize| -> Box<[StemFrame]> {
        let n = parts[0][0].len();
        (lead..n).map(|i| std::array::from_fn(|s| [parts[s][0][i], parts[s][1][i]].map(to_i16))).collect()
    };
    let began = std::time::Instant::now();
    // When the first chunk (where the track plays) was had: how long a stem knob waits after a load.
    let first = std::cell::Cell::new(None);
    // False once the stems are over their budget, or have the span asked: the rest of the song plays as it is.
    let fill = |k: usize, f: Box<[StemFrame]>| {
        if first.get().is_none() {
            first.set(Some(began.elapsed()));
        }
        stems.fill(k, f) && until.is_none_or(|u| !stems.covers(from, u))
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
    }
    let spanned = until.is_some_and(|u| stems.covers(from, u));
    let secs = stems.decoded().saturating_sub(had) as f32 / rate as f32;
    if (complete || spanned) && secs > 0.0 {
        PACE.store((secs / began.elapsed().as_secs_f32().max(1e-3)).to_bits(), std::sync::atomic::Ordering::Relaxed);
        crate::note(&format!(
            "stems: m8w on {} at {model_rate} Hz from {rate} Hz, the first chunk in {} ms, {:.1} s for {secs:.0} s \
             of sound ({}, {:.0} s song)",
            net.chip(),
            first.get().unwrap_or_default().as_millis(),
            began.elapsed().as_secs_f32(),
            if complete {
                "the whole song".to_string()
            } else {
                format!("the mix's span from {:.0} s", from as f32 / rate as f32)
            },
            audio.len() as f32 / rate as f32
        ));
    }
    if net.failed.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(format!("m8w on {} failed; the rest of the track plays as it is", net.chip()));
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
            back(j, (0..SOURCES.len()).map(|_| [&l[..], &r[..]]).collect())
        })
    }

    /// The log's 'stems asked for 6 s of A from 147 s and 10 s of B from 12 s' then 41 s for all 207 s of A and
    /// none of B: stems on load voided the spans. The span asked stands with them on, and a whole-song job on
    /// the deck stops for it until its stems cover it.
    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_planned_span_comes_first_with_stems_on_load() {
        let d = SPANS.len() - 2;
        let was = on_load();
        set_on_load(true);
        ask_span(d, 12.0, 22.0);
        assert_eq!(span(d), Some((12.0, 22.0)));
        let audio = Audio::from_frames(44_100, vec![[0.0; 2]; 44_100 * 40]);
        assert!(span_waits(Some(d), &audio, None), "the whole song gives way to the span");
        assert!(!span_waits(Some(d), &audio, Some(44_100 * 22)), "the span's own job goes on");
        unask(d);
        assert!(span(d).is_none() && !span_waits(Some(d), &audio, None));
        set_on_load(was);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_whole_song_job_goes_on_once_the_stems_cover_the_span() {
        let d = SPANS.len() - 3;
        let rate = 44_100;
        ask_span(d, 12.0, 22.0);
        let audio = Audio::from_frames(rate, vec![[0.0; 2]; rate as usize * 40]);
        let stems = Arc::new(Stems::separated(default_info(), rate, audio.len(), Quality::Fast));
        let chunk = |s: usize| s * rate as usize / CHUNK;
        for k in chunk(12)..=chunk(22) {
            assert!(stems.fill(k, vec![StemFrame::default(); CHUNK].into_boxed_slice()));
        }
        assert!(audio.set_stems(stems));
        assert!(!span_waits(Some(d), &audio, None), "the span is made: the whole song goes on");
        ask_span(d, 2.0, 5.0);
        assert!(span_waits(Some(d), &audio, None), "a span not made yet still comes first");
        unask(d);
    }

    #[test]
    fn stems_that_failed_are_told_until_the_deck_loads_another() {
        let d = 30;
        assert!(!failed(d));
        fail(d);
        assert!(failed(d) && !failed(d - 1));
        unask(d);
        assert!(!failed(d), "a new song waits for its own stems");
    }

    /// What the work around the stem model costs per second of sound at 48 kHz, with the model stubbed out:
    /// `cargo test -p djsugar-engine --release --lib -- --ignored --nocapture around_the_model`.
    /// The log's 'stems asked for 10 s of A from 72 s' then 'stems paused at heat level 2': the span goes on.
    #[test]
    fn a_planned_span_is_never_held_for_heat() {
        let d = SPANS.len() - 1;
        assert!(heat_holds(Some(d), true) && !heat_holds(Some(d), false));
        ask_span(d, 72.0, 82.0);
        assert!(!heat_holds(Some(d), true), "the mix's span is made hot");
        unask(d);
        assert!(heat_holds(Some(d), true) && heat_holds(None, true));
        // The log's 'stems paused at heat level 2: no mix within a minute', then the plan's span asked and 'stems
        // not made in time': the paused job woke only when the phone cooled. A span asked meanwhile ends the wait.
        let looks = std::cell::Cell::new(0);
        let go = || {
            looks.set(looks.get() + 1);
            if looks.get() == 2 {
                ask_span(d, 10.0, 20.0);
            }
            looks.get() < 10
        };
        let went = wait_out_heat(Some(d), || true, &go);
        assert!(went && looks.get() == 2, "it goes on at the next look after the span is asked");
        unask(d);
        assert!(!wait_out_heat(Some(d), || true, &|| false), "a job told to stop stops");
    }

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

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_stream_resampled_in_pieces_is_the_stream_resampled_whole() {
        let x: Vec<f32> = (0..100_000).map(|i| ((i * 7919 % 1013) as f32 / 506.0) - 1.0).collect();
        for (from, to) in [(48_000, 44_100), (44_100, 48_000)] {
            let whole = Resampler::new(from, to).run(&x);
            let mut s = StreamResampler::new(from, to);
            let mut out = Vec::new();
            for piece in x.chunks(3001) {
                s.push(piece, &mut out);
            }
            s.finish(&mut out);
            assert_eq!(out.len(), whole.len());
            assert!(out.iter().zip(&whole).all(|(a, b)| a == b));
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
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

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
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
mod net_tests {
    #[test]
    fn m8w_lets_its_memory_go_some_seconds_after_the_last_stems_job() {
        let s = std::time::Duration::from_secs;
        assert!(!super::let_net_go(s(5), 0), "kept for the next track's stems");
        assert!(!super::let_net_go(s(60), 1), "never while a job holds it");
        assert!(super::let_net_go(s(30), 0));
    }

    #[test]
    fn m8w_goes_to_the_npu_before_the_gpu_and_only_where_its_part_is() {
        use super::{Route, routes};
        assert_eq!(routes(true, true), [Route::Npu, Route::Gpu], "the proven NPU part first");
        assert_eq!(routes(false, true), [Route::Npu]);
        assert_eq!(routes(true, false), [Route::Gpu]);
        assert!(routes(false, false).is_empty(), "the stems wait, then");
    }

    #[test]
    fn the_gpu_compiles_only_while_nothing_plays_and_for_minutes_only_on_a_charger() {
        use super::gpu_held;
        assert!(gpu_held(false, true, false, true).is_some(), "never while a song plays");
        assert!(gpu_held(false, false, false, false).is_none());
        assert!(gpu_held(false, false, true, false).is_some(), "minutes of compile wait for a charger");
        assert!(gpu_held(false, false, true, true).is_none());
        assert!(gpu_held(true, true, true, false).is_none(), "kept programs load at once, any time");
    }

    use super::*;

    /// All of the mix to the vocals: every mask's vocals whole, the rest silent.
    struct Vocals;

    impl Masks for Vocals {
        fn masks(&self, x: &[f32]) -> Result<Vec<f32>, String> {
            let mut m = vec![0.0; 3 * x.len()];
            m[2 * x.len()..].iter_mut().step_by(2).for_each(|v| *v = 1.0);
            Ok(m)
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn chunks_brought_back_match_the_whole_track_brought_back() {
        let (rate, model_rate) = (48_000, djsugar_separation::SAMPLE_RATE);
        let len = 5 * CHUNK + 12_345;
        let native: Vec<f32> =
            (0..len).map(|i| (i as f32 * 0.031).sin() * 0.5 + (i as f32 * 0.0021).sin() * 0.3).collect();
        let model = djsugar_separation::resample(&native, rate, model_rate).unwrap();
        let mut whole: Vec<[Vec<f32>; 2]> = Vec::new();
        let read = |s: usize, e: usize| [model[s..e].to_vec(), model[s..e].to_vec()];
        assert!(djsugar_separation::pieces::in_chunks(
            &M8w::new(Vocals),
            model.len(),
            read,
            0,
            model.len(),
            0,
            |_, parts| {
                whole = parts.iter().map(|[l, r]| [l.to_vec(), r.to_vec()]).collect();
                true
            }
        ));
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
            |len, read, start, fine, back| {
                djsugar_separation::pieces::in_chunks(&M8w::new(Vocals), len, read, start, fine, 0, back)
            },
        );
        assert!(done);
        assert_eq!(seen, len.div_ceil(CHUNK));
        let err = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 1e-4, "{err}");
    }
}
