//! Neural beat and downbeat detection with Beat This! (Foscarin, Schlüter and Widmer, ISMIR 2024; MIT licence)
//! through the `beat-this` crate: it runs after the DSP grid and fits the grid again through its beats, so bar 1
//! lands on a downbeat. On a phone with the model built for its NPU the 30 s chunks run there, the mel on the CPU.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use beat_this::{BeatThis, Model, RtenRuntime, Runtime, Tensor};

use crate::analysis::{tag_tempo, Analysis, TempoHint};
use crate::beats::BeatGrid;
use crate::gridfit;
use crate::separation::model_or_fetch;
use crate::track::Audio;

#[cfg(not(target_os = "android"))]
mod accel;

/// The log-mel front end Beat This! runs on.
pub const MEL: &str = "beat-this-mel.onnx";
/// The small beat model (2M parameters).
pub const SMALL: &str = "beat-this-small.onnx";
/// The small beat model compiled for one chunk on this phone's NPU (`scripts/npu/beat_hub.py`).
pub const PART: &str = "beatthis.onnx";
/// The small beat model for one chunk on LiteRT's GPU delegate, cut so no tensor is wider than an Adreno texture.
pub const GPU_PART: &str = "beatthis.tflite";

/// Each model file and its SHA-256, as the `stem-models` release of DJ Sugar
/// has them (`.github/workflows/stem-models.yml`).
pub const MODELS: [(&str, &str); 2] = [
    (MEL, "fdd59e65c515331308e4c8841edf99972deca646bdf6197744c2a5b7755e3de9"),
    (SMALL, "a5f8d39d989f31859454ba27afe61c5317ca95e4d9373e6853e5361b8937172f"),
];

/// Mel frames the crate hands the beat model at once (30 s); every chunk of a track longer than that is this long.
const CHUNK: usize = 1500;
const MELS: usize = 128;
/// What `detect_until` answers when its track was let go.
pub const STOPPED: &str = "stopped";

static ENABLED: AtomicBool = AtomicBool::new(true);
/// The models couldn't be had (no network, say): stop trying until Beat
/// This! is turned on again, so each track isn't decoded again for nothing.
static UNAVAILABLE: AtomicBool = AtomicBool::new(false);

/// Whether tracks get their beats from Beat This!, unless changed with
/// [`set_enabled`].
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Sets whether tracks analysed from now on get their beats from Beat This!.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
    UNAVAILABLE.store(false, Ordering::Relaxed);
}

/// Whether `analysis` should be refined with [`refine`]: it has a tempo, and
/// its beats came from the DSP analysis while Beat This! is on.
pub fn wanted(analysis: &Analysis) -> bool {
    enabled() && !UNAVAILABLE.load(Ordering::Relaxed) && !analysis.neural_beats && analysis.bpm > 0.0
}

type Rten = <RtenRuntime as Runtime>::Model;

/// Both models on the CPU, loaded once. Each has its own lock, taken for one run: tracks whose beat model is on
/// the NPU share the mel without waiting for each other's whole track.
struct Cpu {
    mel: Mutex<Rten>,
    /// The beat model, read only once a chunk runs on the CPU: where the NPU takes them all it never loads.
    beat: std::sync::OnceLock<Result<(Mutex<Rten>, crate::held::Loaded), String>>,
    beat_at: std::path::PathBuf,
    _loaded: crate::held::Loaded,
}

impl Cpu {
    fn beat(&self) -> anyhow::Result<&Mutex<Rten>> {
        let got = self.beat.get_or_init(|| {
            let net = RtenRuntime.load_model(&self.beat_at).map_err(|e| e.to_string())?;
            let held = crate::held::Loaded::new("Beat This!", "the CPU", crate::held::file_bytes([&self.beat_at]));
            Ok((Mutex::new(net), held))
        });
        got.as_ref().map(|(net, _)| net).map_err(|e| anyhow::anyhow!("{e}"))
    }
}

/// Beat This! on the CPU, loaded for each track and let go after it: a few megabytes read in milliseconds, where
/// kept it would hold its weights and working memory through hours of play.
fn cpu() -> Result<Cpu, String> {
    let loaded = (|| {
        let (mel, beat_at) = (model_or_fetch(MEL, &MODELS)?, model_or_fetch(SMALL, &MODELS)?);
        let _loaded = crate::held::Loaded::new("Beat This!'s mel", "the CPU", crate::held::file_bytes([&mel]));
        let mel = RtenRuntime.load_model(&mel).map(Mutex::new).map_err(|e| e.to_string())?;
        Ok(Cpu { mel, beat: std::sync::OnceLock::new(), beat_at, _loaded })
    })();
    loaded.inspect_err(|_| UNAVAILABLE.store(true, Ordering::Relaxed))
}

/// Where a run's CPU model comes from: the mel's at hand, the beat model's read when first wanted.
type CpuModel<'a> = &'a dyn Fn() -> anyhow::Result<&'a Mutex<Rten>>;

/// The beat model elsewhere than the CPU, one full chunk of mel frames at a time: beat and downbeat logits, or
/// why not (the chunk then runs on the CPU).
trait Chunks: Send + Sync {
    fn run(&self, mel: &[f32]) -> Result<(Vec<f32>, Vec<f32>), String>;
    /// The chip it runs on, as the log names it.
    fn chip(&self) -> &'static str;
    /// Whether its answers were checked against the CPU's: until then each chunk is run on both and compared.
    fn proven(&self) -> bool;
    fn prove(&self);
    /// Gives it up for good on this phone (until the app or the system changes), letting its memory go at once.
    fn give_up(&self, why: &str);
}

/// Least agreement, in dB of the CPU's logits over the difference, of a chip's first chunk with the CPU's: a right
/// export agrees beyond 100 dB in full floats, half floats lose some; another network's logits came within 3-4 dB.
const LEAST_SNR: f32 = 12.0;

/// How far a chip's logits are from the CPU's for one chunk: Ok(dB) where they agree, else why it is given up.
fn compared(cpu: &[f32], got: &[f32]) -> Result<f32, String> {
    let signal: f64 = cpu.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    let noise: f64 = cpu.iter().zip(got).map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2)).sum();
    let db = (10.0 * (signal / noise.max(1e-30)).log10()) as f32;
    if cpu.len() == got.len() && got.iter().all(|x| x.is_finite()) && db >= LEAST_SNR {
        Ok(db)
    } else {
        Err(format!("logits {db:.0} dB from the CPU's, where {LEAST_SNR:.0} dB is the least"))
    }
}

/// One of the models as the crate runs it: on the CPU, or the beat model's full chunks on `npu` until it fails one.
/// Every run asks `stop` first, so a track let go costs at most the chunk under way.
struct Net<'a> {
    cpu: CpuModel<'a>,
    npu: Option<&'a dyn Chunks>,
    stop: &'a dyn Fn() -> bool,
    on_npu: usize,
    on_cpu: usize,
}

impl Model for Net<'_> {
    fn run(&mut self, inputs: &[(&str, &Tensor)]) -> anyhow::Result<HashMap<String, Tensor>> {
        if (self.stop)() {
            anyhow::bail!(STOPPED);
        }
        if let (Some(npu), [(_, mel)]) = (self.npu, inputs) {
            if mel.shape == [1, CHUNK, MELS] {
                let got = npu.run(&mel.data).and_then(|(b, d)| match nonsense(&b, &d) {
                    Some(why) => Err(why.to_owned()),
                    None => Ok((b, d)),
                });
                match got {
                    Ok((beat, downbeat)) if npu.proven() => {
                        self.on_npu += 1;
                        let logits = |data| Tensor { shape: vec![1, CHUNK], data };
                        return Ok(HashMap::from([
                            ("beat".to_owned(), logits(beat)),
                            ("downbeat".to_owned(), logits(downbeat)),
                        ]));
                    }
                    Ok((beat, downbeat)) => {
                        // Its first chunk is checked against the CPU's, which the track keeps either way.
                        self.on_cpu += 1;
                        let cpu = (self.cpu)()?.lock().unwrap_or_else(PoisonError::into_inner).run(inputs)?;
                        let of = |n: &str| cpu.get(n).map_or(&[][..], |t| &t.data[..]);
                        let theirs = [of("beat"), of("downbeat")].concat();
                        match compared(&theirs, &[beat, downbeat].concat()) {
                            Ok(db) => {
                                let chip = npu.chip();
                                crate::note(&format!(
                                    "beats: {chip} gives the CPU's logits within {db:.0} dB, so it \
                                     takes the chunks from now on"
                                ));
                                npu.prove();
                            }
                            Err(why) => self.give_up(npu, &why, true),
                        }
                        return Ok(cpu);
                    }
                    // Wrong numbers are the chip's own doing; a chunk it would not run may run another time.
                    Err(why) => self.give_up(npu, &why, why == NOT_NUMBERS),
                }
            }
        }
        self.on_cpu += 1;
        (self.cpu)()?.lock().unwrap_or_else(PoisonError::into_inner).run(inputs)
    }
}

impl Net<'_> {
    /// Hands the rest of the track to the CPU; `for_good` where the chip's answers were wrong, remembered so.
    fn give_up(&mut self, npu: &dyn Chunks, why: &str, for_good: bool) {
        let (chip, after) = (npu.chip(), "; it is not loaded again until the app or the system changes");
        crate::note(&format!(
            "beats: {chip} failed a chunk, the CPU does the rest of this track: {why}{}",
            if for_good { after } else { "" }
        ));
        if for_good {
            npu.give_up(why);
        }
        self.npu = None;
    }
}

/// What a run found, its time in the mel, and how many beat-model chunks ran on the NPU and on the CPU.
struct Found {
    beats: Vec<f32>,
    downbeats: Vec<f32>,
    mel_ms: u128,
    on_npu: usize,
    on_cpu: usize,
}

/// Beat This! on `audio` with the models in `cpu` and the beat model's chunks on `npu` where it takes them; Err
/// [`STOPPED`] as soon as `stop` says so, checked between pieces of the mel and between chunks.
fn run(
    cpu: &Cpu,
    npu: Option<&dyn Chunks>,
    audio: &Audio,
    span: Option<(usize, usize)>,
    stop: &dyn Fn() -> bool,
) -> Result<Found, String> {
    // Each run of a model is a piece the heat budget paces; nobody waits for the beats in the player page, where
    // the DSP grid stands in, so there a hot phone holds them (keeping the pieces done) until it cools.
    let pace = std::cell::RefCell::new(crate::background::Pace::new("beats"));
    let paced = || stop() || !pace.borrow_mut().between(crate::background::beats_waited_for(), || !stop());
    // The mel's pieces are small and the beat model waits on them: paced too, its 10 s were mostly the pauses.
    let (mel_of, beat_of) = (move || Ok::<_, anyhow::Error>(&cpu.mel), move || cpu.beat());
    let mel = Net { cpu: &mel_of, npu: None, stop, on_npu: 0, on_cpu: 0 };
    let beat = Net { cpu: &beat_of, npu, stop: &paced, on_npu: 0, on_cpu: 0 };
    let mut bt = BeatThis::from_models(mel, beat);
    let mut stream = bt.stream(audio.sample_rate).map_err(|e| e.to_string())?;
    let mut mono = Vec::new();
    if let Some((first, n)) = span {
        for at in (first..first + n).step_by(SPAN_PIECE) {
            if stop() {
                return Err(STOPPED.into());
            }
            let [l, r] = audio.channels(at, SPAN_PIECE.min(first + n - at));
            mono.clear();
            mono.extend(l.iter().zip(&r).map(|(l, r)| (l + r) * 0.5));
            stream.push(&mono).map_err(|e| e.to_string())?;
        }
    } else {
        for chunk in audio.decoded_chunks() {
            if stop() {
                return Err(STOPPED.into());
            }
            mono.clear();
            mono.extend(chunk.iter().map(|f| (f[0] + f[1]) * 0.5));
            stream.push(&mono).map_err(|e| e.to_string())?;
        }
    }
    let found = stream.finish_timed().map_err(|e| e.to_string())?;
    let beat = bt.beat_model_mut();
    // A span's times are from its own start.
    let from = span.map_or(0.0, |(first, _)| first as f32 / audio.sample_rate.max(1) as f32);
    let moved = |v: Vec<f32>| v.into_iter().map(|t| t + from).collect();
    Ok(Found {
        beats: moved(found.analysis.beats),
        downbeats: moved(found.analysis.downbeats),
        mel_ms: found.timing.mel.as_millis(),
        on_npu: beat.on_npu,
        on_cpu: beat.on_cpu,
    })
}

/// Beat and downbeat times (seconds) in the decoded `audio`; Err [`STOPPED`] once `stop` returns true, which it is
/// asked between pieces of work, so a track that left its deck costs at most one more chunk.
pub fn detect_until(audio: &Audio, stop: &dyn Fn() -> bool) -> Result<(Vec<f64>, Vec<f64>), String> {
    detect_span(audio, None, stop)
}

/// As [`detect_until`], over frames `first..first + n` only where `span` says (times still the track's).
fn detect_span(
    audio: &Audio,
    span: Option<(usize, usize)>,
    stop: &dyn Fn() -> bool,
) -> Result<(Vec<f64>, Vec<f64>), String> {
    let asked = Instant::now();
    // One heavy job at a time on a phone, on the NPU or not: they all warm the same chip.
    let Some(_turn) = crate::background::turn_while(crate::background::Work::Beats, || !stop()) else {
        crate::note("beats: dropped while waiting for their turn, the track was let go");
        return Err(STOPPED.into());
    };
    // Asked once the turn is had, so a part loaded while the track waited is used; one still loading is waited
    // for, as the NPU does a track in seconds where the CPU takes minutes.
    let npu = npu_awaited(stop);
    let began = Instant::now();
    let cpu = cpu()?;
    if crate::background::is_low() {
        crate::background::lower_rten_priority();
    }
    let found = run(&cpu, npu.as_deref(), audio, span, stop);
    drop(cpu);
    let found = match found {
        Err(e) if e == STOPPED => {
            crate::note(&format!("beats: stopped after {} ms, its track was let go", began.elapsed().as_millis()));
            return Err(e);
        }
        found => found?,
    };
    let secs = span.map_or(audio.duration(), |(_, n)| n as f64 / f64::from(audio.sample_rate.max(1)));
    let (ms, waited) = (began.elapsed().as_millis(), (began - asked).as_millis());
    let (mel, chip) = (found.mel_ms, npu.as_deref().map_or("the CPU", |n| n.chip()));
    crate::note(&match (found.on_npu, found.on_cpu) {
        (0, _) => format!(
            "beats: {secs:.0} s of track found by Beat This! in {ms} ms (mel {mel} ms), after {waited} ms waiting for \
             its turn"
        ),
        (_, 0) => format!("beats: {secs:.0} s of track found by Beat This! on {chip} in {ms} ms (mel {mel} ms)"),
        (n, c) => format!(
            "beats: {secs:.0} s of track found by Beat This! on {chip} in {ms} ms (mel {mel} ms), {c} of its {} \
             chunks on the CPU",
            n + c
        ),
    });
    let secs = |v: Vec<f32>| v.into_iter().map(f64::from).collect();
    Ok((secs(found.beats), secs(found.downbeats)))
}

/// Where this phone's NPU parts are, once the app has them.
#[cfg(target_os = "android")]
static NPU: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Runs the beat model on the GPU or the NPU, with the parts in `dir`, from the next track on.
#[cfg(target_os = "android")]
pub fn set_npu(dir: std::path::PathBuf) {
    // The NPU side finds its half of QNN here.
    std::env::set_var("ADSP_LIBRARY_PATH", &dir);
    if let Some(cache) = crate::cache::cache_dir() {
        djsugar_infer::litert::set_cache(cache.join("gpu"));
    }
    // Loaded ahead from the launch on (see [`crate::preload`]).
    let _ = NPU.set(dir);
}

/// The beat model on this phone's GPU or NPU, once its part is on hand and loaded; None while it loads, where there
/// is no part for this phone, or where both refused it or it failed a chunk (the CPU then does every track).
#[cfg(target_os = "android")]
enum State {
    Loading,
    Ready(Arc<Part>),
    Refused,
    /// The GPU's compile was put off: asked again with the next track.
    Waiting,
}

#[cfg(target_os = "android")]
static STATE: Mutex<Option<State>> = Mutex::new(None);

/// How long a track waits for the beat part still to load before the CPU takes it.
#[cfg(target_os = "android")]
const LOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// [`npu`], waited for while its part is on hand but not yet loaded (the first song settling, or the load under
/// way), at most [`LOAD_WAIT`] and only while `stop` is false.
#[cfg(target_os = "android")]
fn npu_awaited(stop: &dyn Fn() -> bool) -> Option<Arc<dyn Chunks>> {
    let began = Instant::now();
    let mut said = false;
    loop {
        if let Some(part) = npu() {
            if said {
                crate::note(&format!("beats: waited {} ms for Beat This! to load", began.elapsed().as_millis()));
            }
            return Some(part);
        }
        let coming = NPU.get().is_some_and(|d| d.join(PART).is_file() || d.join(GPU_PART).is_file())
            && matches!(&*STATE.lock().unwrap_or_else(PoisonError::into_inner), None | Some(State::Loading));
        if !coming || stop() || began.elapsed() >= LOAD_WAIT {
            return None;
        }
        if !said {
            crate::note(
                "beats: Beat This! is still loading; the track waits for it rather than take minutes on the CPU",
            );
            said = true;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

#[cfg(not(target_os = "android"))]
fn npu_awaited(_stop: &dyn Fn() -> bool) -> Option<Arc<dyn Chunks>> {
    npu()
}

#[cfg(target_os = "android")]
fn npu() -> Option<Arc<dyn Chunks>> {
    npu_from(false)
}

/// [`npu`]; `ahead`, it loads before the first song has settled too while nothing plays.
#[cfg(target_os = "android")]
fn npu_from(ahead: bool) -> Option<Arc<dyn Chunks>> {
    use crate::separation::{gpu_held, routes, Route};
    let lock = || STATE.lock().unwrap_or_else(PoisonError::into_inner);
    {
        let mut state = lock();
        match &*state {
            Some(State::Ready(p)) if p.failed.load(Ordering::Relaxed) => {
                // Let go here too: tracks under way drop their own hold when they end.
                *state = Some(State::Refused);
                return None;
            }
            Some(State::Ready(p)) => return Some(p.clone()),
            Some(_) => return None,
            None => {}
        }
        let dir = NPU.get()?;
        // Loaded beside the start, the NPU's context held the audio off its core: the CPU finds beats till then.
        if !crate::background::first_song_settled() && !(ahead && !crate::background::playing()) {
            return None;
        }
        if !dir.join(PART).is_file() && !dir.join(GPU_PART).is_file() {
            crate::note("beats: no Beat This! part for this phone, the CPU finds the beats");
            *state = Some(State::Refused);
            return None;
        }
        *state = Some(State::Loading);
    }
    let dir = NPU.get()?.clone();
    let (mut state, mut ready) = (State::Refused, None);
    for route in routes(dir.join(GPU_PART).is_file(), dir.join(PART).is_file()) {
        let chip = route.name();
        let file = match route {
            Route::Gpu => GPU_PART,
            Route::Npu => PART,
        };
        if let Some(why) = djsugar_infer::litert::given_up(&dir, file) {
            crate::note(&format!(
                "beats: {chip} is passed over for Beat This!: {why} (remembered from an earlier start)"
            ));
            continue;
        }
        if route == Route::Gpu {
            let compiled = djsugar_infer::litert::compiled(&dir, GPU_PART);
            if let Some(why) = gpu_held(compiled, crate::background::playing(), false, crate::background::charging()) {
                static SAID: AtomicBool = AtomicBool::new(false);
                if !SAID.swap(true, Ordering::Relaxed) {
                    crate::note(&format!("beats: Beat This! waits for the GPU: {why}"));
                }
                // Asked again with a later track, when nothing may play.
                state = State::Waiting;
                continue;
            }
            if !compiled {
                crate::note(
                    "beats: compiling Beat This! for the GPU while nothing plays, once for this app and system",
                );
            }
        }
        crate::note(&format!("beats: loading Beat This! onto {chip}, the track waits for it"));
        let began = Instant::now();
        let opened = match route {
            Route::Gpu => djsugar_infer::litert::Gpu::open(&dir, GPU_PART).map(Core::Gpu),
            Route::Npu => {
                djsugar_infer::qnn::set_heat(crate::background::heat());
                let opened = crate::npu::open("Beat This!", || djsugar_asr::npu::Part::open(&dir, PART)).map(Core::Npu);
                djsugar_asr::npu::take_loads().iter().for_each(|l| crate::note(&format!("npu: {l}")));
                opened
            }
        };
        match opened {
            Ok(core) => {
                crate::note(&format!("beats: Beat This! on {chip}, loaded in {} ms", began.elapsed().as_millis()));
                // Checked on an earlier track with this app and system, its first chunk need not run on the CPU too.
                let proven = AtomicBool::new(djsugar_infer::litert::proven(&dir, file));
                let (core, failed) = (Mutex::new(Some(core)), AtomicBool::new(false));
                let on_disk = [dir.join(file), dir.join(file).with_extension("bin")];
                let _loaded = crate::held::Loaded::new("Beat This!", chip, crate::held::file_bytes(&on_disk));
                let used = Mutex::new(Instant::now());
                let part = Arc::new(Part { core, route, dir: dir.clone(), failed, proven, used, _loaded });
                (state, ready) = (State::Ready(part.clone()), Some(part as Arc<dyn Chunks>));
                break;
            }
            Err(e) => crate::note(&format!("beats: {chip} would not take Beat This!: {e}")),
        }
    }
    if ready.is_none() {
        crate::note("beats: the CPU finds the beats");
    }
    *lock() = if let State::Waiting = state { None } else { Some(state) };
    ready
}

/// What half floats gone wrong give: the one answer that is never the input's doing.
const NOT_NUMBERS: &str = "logits that are not numbers";

/// Why logits the NPU gave for one chunk cannot be beats, if they cannot: the track then goes on on the CPU.
fn nonsense(beat: &[f32], downbeat: &[f32]) -> Option<&'static str> {
    if beat.len() != CHUNK || downbeat.len() != CHUNK {
        Some("logits of the wrong length")
    } else if !beat.iter().chain(downbeat).all(|x| x.is_finite()) {
        Some(NOT_NUMBERS)
    } else if beat.iter().all(|&x| x == beat[0]) {
        Some("logits all the same, as from a part that ran on nothing")
    } else {
        None
    }
}

/// Where the beat and the downbeat are among outputs named output_<k>: by k, not by the order they are listed in.
#[cfg(any(target_os = "android", test))]
fn source_order(names: &[String]) -> Option<[usize; 2]> {
    let k = |n: &String| n.strip_prefix("output_")?.parse::<usize>().ok();
    let ks: Vec<usize> = names.iter().map(k).collect::<Option<_>>()?;
    let at = |want| ks.iter().position(|&x| x == want);
    Some([at(*ks.iter().min()?)?, at(*ks.iter().max()?)?]).filter(|[b, d]| b != d)
}

/// The beat model loaded on one chip.
#[cfg(target_os = "android")]
enum Core {
    Gpu(djsugar_infer::litert::Gpu),
    Npu(djsugar_asr::npu::Part),
}

#[cfg(target_os = "android")]
struct Part {
    /// None once given up: its memory (1.4 GB held on the GPU) goes then, not when the last track ends.
    core: Mutex<Option<Core>>,
    route: crate::separation::Route,
    dir: std::path::PathBuf,
    /// Set once a chunk failed: later tracks go to the CPU.
    failed: AtomicBool,
    proven: AtomicBool,
    /// When a chunk last ran: on the NPU its context is let go once idle ([`crate::npu`]).
    used: Mutex<Instant>,
    _loaded: crate::held::Loaded,
}

/// Lets Beat This!'s NPU context go if no track holds it and no chunk ran for `idle`: true if it did. The next
/// track loads it again.
#[cfg(target_os = "android")]
pub(crate) fn let_go_npu(idle: std::time::Duration) -> bool {
    let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(State::Ready(p)) = &*state else { return false };
    let idle_for = p.used.lock().unwrap_or_else(PoisonError::into_inner).elapsed();
    if p.route != crate::separation::Route::Npu || Arc::strong_count(p) > 1 || idle_for < idle {
        return false;
    }
    *state = None;
    true
}

#[cfg(not(target_os = "android"))]
pub(crate) fn let_go_npu(_idle: std::time::Duration) -> bool {
    false
}

#[cfg(target_os = "android")]
impl Part {
    /// The model's file on its chip.
    fn file(&self) -> &'static str {
        if self.route == crate::separation::Route::Gpu {
            GPU_PART
        } else {
            PART
        }
    }
}

#[cfg(target_os = "android")]
impl Chunks for Part {
    fn run(&self, mel: &[f32]) -> Result<(Vec<f32>, Vec<f32>), String> {
        // The NPU refuses work behind other apps: wait for the screen rather than lose it to the CPU for good.
        crate::background::pause_while_away("beats");
        // One input, so by position. The GPU's export gives beat, downbeat in that order. The NPU's outputs come
        // renamed output_<k>, k in the source's order, but the part lists them in another order.
        let core = self.core.lock().unwrap_or_else(PoisonError::into_inner);
        *self.used.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
        let (got, order) = match &*core {
            Some(Core::Gpu(g)) => (g.run_all(&[(&[1, CHUNK, MELS], mel)]), Ok(Some([0, 1]))),
            Some(Core::Npu(p)) => (p.run_all(&[(&[1, CHUNK, MELS], mel)]), p.output_names().map(|n| source_order(&n))),
            None => (Err("given up".to_owned()), Ok(None)),
        };
        match (got, order) {
            (Ok(mut outs), Ok(Some([b, d]))) if outs.len() == 2 && b < 2 && d < 2 => {
                Ok((std::mem::take(&mut outs[b]), std::mem::take(&mut outs[d])))
            }
            (got, order) => {
                self.failed.store(true, Ordering::Relaxed);
                Err(got.err().or(order.err()).unwrap_or_else(|| "not two outputs named output_<k>".into()))
            }
        }
    }

    fn chip(&self) -> &'static str {
        self.route.name()
    }

    fn proven(&self) -> bool {
        self.proven.load(Ordering::Relaxed)
    }

    fn prove(&self) {
        self.proven.store(true, Ordering::Relaxed);
        djsugar_infer::litert::prove(&self.dir, self.file());
    }

    fn give_up(&self, why: &str) {
        self.failed.store(true, Ordering::Relaxed);
        djsugar_infer::litert::give_up(&self.dir, self.file(), &format!("it gave {why}"));
        if self.core.lock().unwrap_or_else(PoisonError::into_inner).take().is_some() {
            crate::note(&format!("beats: Beat This! let go of {}, and the memory it held there", self.chip()));
        }
    }
}

/// Off a phone the chunks go to Core ML or ONNX Runtime where their part is on hand.
#[cfg(not(target_os = "android"))]
fn npu() -> Option<Arc<dyn Chunks>> {
    accel::part()
}

/// Runs the beat model's chunks through Core ML (Apple) or ONNX Runtime (a desktop) with the part in `dir`.
#[cfg(not(target_os = "android"))]
pub fn set_accel(dir: std::path::PathBuf) {
    accel::set_dir(dir);
}

/// Loads Beat This! ahead where it is not yet (see [`crate::preload`]): true once loaded.
#[cfg(target_os = "android")]
pub(crate) fn load_ahead() -> bool {
    npu_from(true).is_some()
}

/// Off a phone: loaded once its accelerator took it, or once none would and the CPU's models are on hand.
#[cfg(not(target_os = "android"))]
pub(crate) fn load_ahead() -> bool {
    accel::part().is_some()
        || (accel::refused() && MODELS.iter().all(|&(name, _)| model_or_fetch(name, &MODELS).is_ok()))
}

/// Gives `analysis` the grid Beat This!'s beats and downbeats fit, at the tempo of those beats folded into the BPM range (the
/// DSP tempo can be far off on slow, soft music, so it isn't used); the range is the track's genre's when it has a known one.
/// A tempo from tags (in `hint`, as [`crate::analysis::analyse`] takes it) stays steady, with bar 1 moved onto a downbeat.
pub fn refine(analysis: &mut Analysis, audio: &Audio, hint: impl Into<TempoHint>) -> Result<(), String> {
    refine_until(analysis, audio, hint, &|| false)
}

/// As [`refine`], given up with Err [`STOPPED`] once `stop` returns true (the track left its deck).
pub fn refine_until(
    analysis: &mut Analysis,
    audio: &Audio,
    hint: impl Into<TempoHint>,
    stop: &dyn Fn() -> bool,
) -> Result<(), String> {
    let hint = hint.into();
    let bpm_hint = hint.bpm;
    let span = steady_span(analysis, tag_tempo(bpm_hint), audio.len(), audio.sample_rate);
    let (beats, downbeats) = detect_span(audio, span, stop)?;
    let (beats, bpm) = in_range(beats, &downbeats, hint.range());
    let fitted = gridfit::fit(&beats, Some(&downbeats), bpm).ok_or("too few beats to fit a grid")?;
    let grid = match tag_tempo(bpm_hint) {
        // From a span, the phase it heard is carried back to the beat nearest the DSP's first.
        Some(bpm) => {
            let (heard, period) = (fitted.grid.markers()[0].seconds, 60.0 / bpm);
            let back = if span.is_some() { ((heard - analysis.first_beat) / period).round() * period } else { 0.0 };
            BeatGrid::constant(bpm, heard - back)
        }
        None => fitted.grid,
    };
    // Bars start where the model hears downbeats, so their lengths follow the song (9/8 as 2+2+2+3 too).
    let grid = grid.with_downbeats(&downbeats);
    analysis.bpm = grid.main_bpm(audio.duration());
    analysis.first_beat = grid.first_beat();
    analysis.grid = grid;
    analysis.grid_unsure = fitted.unsure;
    // Measured on the grid kept, bars and all: a tag's tempo the beats do not follow scores low.
    analysis.grid_fit = gridfit::share_on(&beats, &analysis.grid) as f32;
    analysis.neural_beats = true;
    Ok(())
}

/// Seconds of a steady song Beat This! hears where the tag's tempo and a sure DSP grid agree.
const SPAN_SECS: f64 = 60.0;
/// Frames pushed to the model at once from a span.
const SPAN_PIECE: usize = 1 << 16;

/// The frames `(first, n)` mid-song that settle a steady song's phase and bars: where its tags' `tag` tempo and a
/// sure DSP grid of `analysis` agree (one tempo, its beats on it), the rest only repeats them. None: the whole song.
fn steady_span(analysis: &Analysis, tag: Option<f64>, frames: usize, rate: u32) -> Option<(usize, usize)> {
    let tag = tag?;
    let agree = (analysis.bpm / tag - 1.0).abs() < 0.005;
    let sure = analysis.grid_fit >= 0.9 && !analysis.grid_unsure && analysis.grid.markers().len() <= 1;
    let n = (SPAN_SECS * f64::from(rate)) as usize;
    (agree && sure && frames > n * 2).then(|| ((frames - n) / 2, n))
}

/// The tempo of `beats` (from the median gap) and the beats at that tempo,
/// halved or doubled into `range`: halving keeps the beats that fall on
/// more downbeats, doubling adds one between each two.
fn in_range(mut beats: Vec<f64>, downbeats: &[f64], (lo, hi): (f64, f64)) -> (Vec<f64>, f64) {
    let tempo = |beats: &[f64]| {
        let mut gaps: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
        if gaps.is_empty() {
            return 0.0;
        }
        let mid = gaps.len() / 2;
        60.0 / *gaps.select_nth_unstable_by(mid, f64::total_cmp).1
    };
    let mut bpm = tempo(&beats);
    // Twice is enough for any range at least an octave wide.
    for _ in 0..2 {
        if bpm > hi {
            let on_downbeat = |&b: &f64| downbeats.iter().any(|d| (d - b).abs() < 0.07);
            let odd = beats.iter().skip(1).step_by(2).filter(|b| on_downbeat(b)).count();
            let even = beats.iter().step_by(2).filter(|b| on_downbeat(b)).count();
            beats = beats.into_iter().skip(usize::from(odd > even)).step_by(2).collect();
        } else if bpm > 0.0 && bpm < lo {
            let mids: Vec<f64> = beats.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect();
            beats.extend(mids);
            beats.sort_by(f64::total_cmp);
        } else {
            break;
        }
        bpm = tempo(&beats);
    }
    (beats, bpm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyse;
    use crate::synth;

    #[test]
    fn a_steady_song_its_tags_agree_with_is_heard_over_a_minute_mid_song() {
        let audio = synth::render_with(124.0, 0.3, 200.0, 7);
        let mut a = analyse(&audio, None);
        a.grid = BeatGrid::constant(124.0, 0.3);
        (a.bpm, a.grid_fit, a.grid_unsure) = (124.0, 0.95, false);
        let (frames, rate) = (audio.len(), audio.sample_rate);
        let (first, n) = steady_span(&a, Some(124.0), frames, rate).expect("a span");
        assert_eq!(n, 60 * rate as usize);
        assert!(first > 0 && first + n < frames);
        assert!(steady_span(&a, Some(93.0), frames, rate).is_none(), "a tag the grid is not at");
        assert!(steady_span(&a, None, frames, rate).is_none(), "no tag");
        a.grid_unsure = true;
        assert!(steady_span(&a, Some(124.0), frames, rate).is_none(), "an unsure grid");
        a.grid_unsure = false;
        a.grid_fit = f32::NAN;
        assert!(steady_span(&a, Some(124.0), frames, rate).is_none(), "a fit not known");
    }

    #[test]
    fn folds_the_beats_tempo_into_the_range() {
        let at = |bpm: f64, n: usize| (0..n).map(|k| 0.3 + k as f64 * 60.0 / bpm).collect::<Vec<_>>();
        let (beats, bpm) = in_range(at(67.2, 100), &[], (60.0, 180.0));
        assert_eq!(beats.len(), 100);
        assert!((bpm - 67.2).abs() < 0.01, "{bpm}");
        // Too fast: every other beat, the ones on downbeats.
        let fast = at(200.0, 100);
        let downbeats: Vec<f64> = fast.iter().skip(1).step_by(8).copied().collect();
        let (beats, bpm) = in_range(fast.clone(), &downbeats, (60.0, 180.0));
        assert!((bpm - 100.0).abs() < 0.01, "{bpm}");
        assert_eq!(beats[0], fast[1]);
        // Too slow: a beat between each two.
        let (beats, bpm) = in_range(at(62.0, 50), &[], (70.0, 180.0));
        assert!((bpm - 124.0).abs() < 0.01, "{bpm}");
        assert_eq!(beats.len(), 99);
    }

    /// Runs only where `DJSUGAR_MODELS` names a folder with the models: ones the app downloaded for the user are left
    /// alone, since loading them here would change the grids the other tests expect.
    #[test]
    fn puts_bar_one_on_a_downbeat() {
        let named = std::env::var_os("DJSUGAR_MODELS").is_some();
        if !named || MODELS.iter().any(|(n, _)| crate::separation::model(n).is_none()) {
            eprintln!("skipped: no Beat This! models in DJSUGAR_MODELS");
            return;
        }
        let audio = synth::render_with(124.0, 0.3, 40.0, 7);
        let mut a = analyse(&audio, None);
        refine(&mut a, &audio, None).unwrap();
        assert!(a.neural_beats);
        assert!(!a.grid.is_dynamic(), "{:?}", a.grid);
        assert!((a.bpm - 124.0).abs() < 0.1, "{}", a.bpm);
        let beat = 60.0 / 124.0;
        let off = (a.first_beat - 0.3).rem_euclid(beat);
        assert!(off.min(beat - off) < 0.03, "first beat {}", a.first_beat);
    }

    /// The beat model on a second CPU copy, as the NPU part would run it, counting its chunks; `fail` turns it down.
    struct Stub {
        beat: Mutex<Rten>,
        calls: std::sync::atomic::AtomicUsize,
        fail: bool,
        /// Scales its logits: far from 1, its answers are wrong as half floats gone bad are.
        scale: f32,
        proven: AtomicBool,
        given_up: Mutex<Vec<String>>,
    }

    impl Chunks for Stub {
        fn run(&self, mel: &[f32]) -> Result<(Vec<f32>, Vec<f32>), String> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            if self.fail {
                return Err("refused".into());
            }
            let t = Tensor { shape: vec![1, CHUNK, MELS], data: mel.to_vec() };
            let mut out = self.beat.lock().unwrap().run(&[("spectrogram", &t)]).map_err(|e| e.to_string())?;
            let mut take =
                |n: &str| out.remove(n).map(|t| t.data.iter().map(|x| x * self.scale).collect()).ok_or("none");
            Ok((take("beat")?, take("downbeat")?))
        }

        fn chip(&self) -> &'static str {
            "the GPU"
        }

        fn proven(&self) -> bool {
            self.proven.load(Ordering::Relaxed)
        }

        fn prove(&self) {
            self.proven.store(true, Ordering::Relaxed);
        }

        fn give_up(&self, why: &str) {
            self.given_up.lock().unwrap().push(why.to_owned());
        }
    }

    fn models() -> Option<(Arc<Cpu>, impl Fn(bool, f32) -> Stub)> {
        if std::env::var_os("DJSUGAR_MODELS").is_none()
            || MODELS.iter().any(|(n, _)| crate::separation::model(n).is_none())
        {
            eprintln!("skipped: no Beat This! models in DJSUGAR_MODELS");
            return None;
        }
        let small = crate::separation::model(SMALL)?;
        let stub = move |fail, scale| Stub {
            beat: Mutex::new(RtenRuntime.load_model(&small).unwrap()),
            calls: 0.into(),
            fail,
            scale,
            proven: false.into(),
            given_up: Mutex::default(),
        };
        Some((cpu().unwrap().into(), stub))
    }

    /// The compiled part lists its outputs as output_1, output_0: the beat is output_0 wherever it is listed.
    #[test]
    fn npu_outputs_are_taken_by_their_number() {
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(source_order(&n(&["output_1", "output_0"])), Some([1, 0]));
        assert_eq!(source_order(&n(&["output_0", "output_1"])), Some([0, 1]));
        assert_eq!(source_order(&n(&["beat", "downbeat"])), None);
    }

    /// Logits that cannot be beats are told apart from real ones, so the track goes back to the CPU.
    #[test]
    fn nonsense_from_the_npu_is_refused() {
        let real: Vec<f32> = (0..CHUNK).map(|i| (i % 7) as f32 - 3.0).collect();
        assert_eq!(nonsense(&real, &real), None);
        assert!(nonsense(&real[1..], &real).is_some());
        assert!(nonsense(&vec![0.0; CHUNK], &real).is_some());
        let mut nan = real.clone();
        nan[5] = f32::NAN;
        assert!(nonsense(&real, &nan).is_some());
    }

    /// The chunks run elsewhere give the beats the CPU gives; a refusal hands the track back to the CPU at once.
    #[test]
    fn chunks_on_the_npu_give_the_cpu_beats() {
        let Some((cpu, stub)) = models() else { return };
        let audio = synth::render_with(124.0, 0.3, 70.0, 7);
        let want = run(&cpu, None, &audio, None, &|| false).unwrap();
        assert_eq!((want.on_npu, want.on_cpu), (0, 3));
        let npu = stub(false, 1.0);
        let got = run(&cpu, Some(&npu), &audio, None, &|| false).unwrap();
        assert_eq!((got.on_npu, got.on_cpu), (2, 1), "its first chunk is checked on the CPU");
        assert!(npu.proven());
        assert_eq!((&got.beats, &got.downbeats), (&want.beats, &want.downbeats));
        assert!(want.beats.len() > 100, "{}", want.beats.len());
        let refused = stub(true, 1.0);
        let got = run(&cpu, Some(&refused), &audio, None, &|| false).unwrap();
        assert_eq!(refused.calls.load(Ordering::Relaxed), 1);
        assert_eq!((got.on_npu, got.on_cpu), (0, 3));
        assert_eq!(got.beats, want.beats);
        assert!(refused.given_up.lock().unwrap().is_empty(), "a chunk not run is not held against the chip");
        let wrong = stub(false, -3.0);
        let got = run(&cpu, Some(&wrong), &audio, None, &|| false).unwrap();
        assert_eq!((wrong.calls.load(Ordering::Relaxed), got.on_npu, got.on_cpu), (1, 0, 3));
        assert_eq!(got.beats, want.beats, "the wrong chip's answers are never used");
        assert!(wrong.given_up.lock().unwrap()[0].contains("dB from the CPU's"));
    }

    /// A chip's chunk is given up where it is not numbers or far from the CPU's, and kept where it is near.
    #[test]
    fn a_chips_first_chunk_is_judged_against_the_cpus() {
        let cpu: Vec<f32> = (0..2 * CHUNK).map(|i| ((i % 25) as f32 - 12.0) * 0.5).collect();
        let near: Vec<f32> = cpu.iter().map(|x| x * 1.001 + 0.001).collect();
        assert!(compared(&cpu, &near).is_ok_and(|db| db > 40.0));
        let half: Vec<f32> = cpu.iter().map(|x| x * 0.5).collect();
        assert!(compared(&cpu, &half).is_err(), "6 dB is not the CPU's answer");
        let nan = vec![f32::NAN; 2 * CHUNK];
        assert!(compared(&cpu, &nan).is_err());
        assert!(compared(&cpu, &cpu[1..]).is_err());
    }

    /// A track let go costs at most the chunk under way, on either path.
    #[test]
    fn stops_within_a_chunk() {
        let Some((cpu, stub)) = models() else { return };
        let audio = synth::render_with(124.0, 0.3, 100.0, 7);
        let npu = stub(false, 1.0);
        let stop = || npu.calls.load(Ordering::Relaxed) >= 1;
        assert_eq!(run(&cpu, Some(&npu), &audio, None, &stop).err().as_deref(), Some(STOPPED));
        assert_eq!(npu.calls.load(Ordering::Relaxed), 1);
        let began = Instant::now();
        assert_eq!(run(&cpu, None, &audio, None, &|| true).err().as_deref(), Some(STOPPED));
        assert!(began.elapsed().as_millis() < 50, "{:?}", began.elapsed());
        let mut a = analyse(&audio, None);
        assert_eq!(refine_until(&mut a, &audio, None, &|| true), Err(STOPPED.into()));
        assert!(!a.neural_beats);
    }

    /// What share of the work the NPU can take: the mel stays on the CPU. `DJSUGAR_MODELS=<dir> cargo test -p
    /// djsugar-engine --lib -- --ignored --nocapture beatthis::tests::mel_and_model_times`.
    #[test]
    #[ignore]
    fn mel_and_model_times() {
        let Some((cpu, _)) = models() else { return };
        let audio = synth::render_with(124.0, 0.3, 180.0, 7);
        let mono: Vec<f32> = audio.decoded_chunks().flatten().map(|f| (f[0] + f[1]) * 0.5).collect();
        let c: &Cpu = &cpu;
        let (mel_of, beat_of) = (move || Ok::<_, anyhow::Error>(&c.mel), move || c.beat());
        let mel = Net { cpu: &mel_of, npu: None, stop: &|| false, on_npu: 0, on_cpu: 0 };
        let beat = Net { cpu: &beat_of, npu: None, stop: &|| false, on_npu: 0, on_cpu: 0 };
        let mut bt = BeatThis::from_models(mel, beat);
        for _ in 0..3 {
            let t = bt.analyze_audio_timed(&mono, audio.sample_rate).unwrap().timing;
            let per_min = |d: std::time::Duration| d.as_secs_f64() * 1000.0 / 3.0;
            println!(
                "per minute of sound: mel {:.0} ms, beat model {:.0} ms, peaks {:.1} ms",
                per_min(t.mel),
                per_min(t.predict),
                per_min(t.decode)
            );
        }
    }
}
