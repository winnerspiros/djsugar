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
    beat: Mutex<Rten>,
}

fn cpu() -> Result<Arc<Cpu>, String> {
    static CPU: Mutex<Option<Arc<Cpu>>> = Mutex::new(None);
    let mut cpu = CPU.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(c) = &*cpu {
        return Ok(c.clone());
    }
    let loaded = (|| {
        let load = |name| {
            let path = model_or_fetch(name, &MODELS)?;
            RtenRuntime.load_model(&path).map(Mutex::new).map_err(|e| e.to_string())
        };
        Ok(Arc::new(Cpu { mel: load(MEL)?, beat: load(SMALL)? }))
    })();
    match loaded {
        Ok(c) => Ok(cpu.insert(c).clone()),
        Err(e) => {
            UNAVAILABLE.store(true, Ordering::Relaxed);
            Err(e)
        }
    }
}

/// The beat model elsewhere than the CPU, one full chunk of mel frames at a time: beat and downbeat logits, or
/// why not (the chunk then runs on the CPU).
trait Chunks: Send + Sync {
    fn run(&self, mel: &[f32]) -> Result<(Vec<f32>, Vec<f32>), String>;
}

/// One of the models as the crate runs it: on the CPU, or the beat model's full chunks on `npu` until it fails one.
/// Every run asks `stop` first, so a track let go costs at most the chunk under way.
struct Net<'a> {
    cpu: &'a Mutex<Rten>,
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
                match npu.run(&mel.data) {
                    Ok((beat, downbeat)) if nonsense(&beat, &downbeat).is_none() => {
                        self.on_npu += 1;
                        let logits = |data| Tensor { shape: vec![1, CHUNK], data };
                        return Ok(HashMap::from([
                            ("beat".to_owned(), logits(beat)),
                            ("downbeat".to_owned(), logits(downbeat)),
                        ]));
                    }
                    got => {
                        let why = match got {
                            Ok((beat, downbeat)) => nonsense(&beat, &downbeat).unwrap_or_default().to_owned(),
                            Err(why) => why,
                        };
                        crate::note(&format!("beats: the NPU failed a chunk, the CPU does the rest: {why}"));
                        self.npu = None;
                    }
                }
            }
        }
        self.on_cpu += 1;
        self.cpu.lock().unwrap_or_else(PoisonError::into_inner).run(inputs)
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
fn run(cpu: &Cpu, npu: Option<&dyn Chunks>, audio: &Audio, stop: &dyn Fn() -> bool) -> Result<Found, String> {
    // Each run of a model is a piece the heat budget paces; nobody waits for the beats in the player page, where
    // the DSP grid stands in, so there a hot phone holds them (keeping the pieces done) until it cools.
    let pace = std::cell::RefCell::new(crate::background::Pace::new("beats"));
    let paced = || stop() || !pace.borrow_mut().between(!crate::background::player(), || !stop());
    let net = |m, npu| Net { cpu: m, npu, stop: &paced, on_npu: 0, on_cpu: 0 };
    let mut bt = BeatThis::from_models(net(&cpu.mel, None), net(&cpu.beat, npu));
    let mut stream = bt.stream(audio.sample_rate).map_err(|e| e.to_string())?;
    let mut mono = Vec::new();
    for chunk in audio.decoded_chunks() {
        if stop() {
            return Err(STOPPED.into());
        }
        mono.clear();
        mono.extend(chunk.iter().map(|f| (f[0] + f[1]) * 0.5));
        stream.push(&mono).map_err(|e| e.to_string())?;
    }
    let found = stream.finish_timed().map_err(|e| e.to_string())?;
    let beat = bt.beat_model_mut();
    Ok(Found {
        beats: found.analysis.beats,
        downbeats: found.analysis.downbeats,
        mel_ms: found.timing.mel.as_millis(),
        on_npu: beat.on_npu,
        on_cpu: beat.on_cpu,
    })
}

/// Beat and downbeat times (seconds) in the decoded `audio`; Err [`STOPPED`] once `stop` returns true, which it is
/// asked between pieces of work, so a track that left its deck costs at most one more chunk.
pub fn detect_until(audio: &Audio, stop: &dyn Fn() -> bool) -> Result<(Vec<f64>, Vec<f64>), String> {
    let asked = Instant::now();
    let npu = npu();
    // One heavy job at a time on a phone, on the NPU or not: they all warm the same chip.
    let Some(_turn) = crate::background::turn_while(crate::background::Work::Beats, || !stop()) else {
        crate::note("beats: dropped while waiting for their turn, the track was let go");
        return Err(STOPPED.into());
    };
    let began = Instant::now();
    let cpu = cpu()?;
    if crate::background::is_low() {
        crate::background::lower_rten_priority();
    }
    let found = match run(&cpu, npu.as_deref(), audio, stop) {
        Err(e) if e == STOPPED => {
            crate::note(&format!("beats: stopped after {} ms, its track was let go", began.elapsed().as_millis()));
            return Err(e);
        }
        found => found?,
    };
    let (secs, ms, waited) = (audio.duration(), began.elapsed().as_millis(), (began - asked).as_millis());
    let mel = found.mel_ms;
    crate::note(&match (found.on_npu, found.on_cpu) {
        (0, _) => format!(
            "beats: {secs:.0} s of track found by Beat This! in {ms} ms (mel {mel} ms), after {waited} ms waiting for \
             its turn"
        ),
        (_, 0) => format!("beats: {secs:.0} s of track found by Beat This! on the NPU in {ms} ms (mel {mel} ms)"),
        (n, c) => format!(
            "beats: {secs:.0} s of track found by Beat This! on the NPU in {ms} ms (mel {mel} ms), {c} of its {} \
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
    if NPU.set(dir).is_ok() {
        // Loaded off every track once the first song plays steadily: the tracks meanwhile run on the CPU.
        std::thread::spawn(|| {
            crate::background::wait_for_first_song("beats: loading Beat This! onto the NPU");
            npu()
        });
    }
}

/// The beat model on this phone's GPU or NPU, once its part is on hand and loaded; None while it loads, where there
/// is no part for this phone, or where both refused it or it failed a chunk (the CPU then does every track).
#[cfg(target_os = "android")]
fn npu() -> Option<Arc<dyn Chunks>> {
    use crate::separation::{routes, Route};
    enum State {
        Loading,
        Ready(Arc<Part>),
        Refused,
    }
    static STATE: Mutex<Option<State>> = Mutex::new(None);
    let lock = || STATE.lock().unwrap_or_else(PoisonError::into_inner);
    {
        let mut state = lock();
        match &*state {
            Some(State::Ready(p)) if p.failed.load(Ordering::Relaxed) => *state = Some(State::Refused),
            Some(State::Ready(p)) => return Some(p.clone()),
            Some(_) => return None,
            None => {}
        }
        let dir = NPU.get()?;
        // Loaded beside the start, the NPU's context held the audio off its core: the CPU finds beats till then.
        if !crate::background::first_song_settled() {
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
        crate::note(&format!("beats: loading Beat This! onto {chip}, the CPU finds the beats meanwhile"));
        let began = Instant::now();
        let opened = match route {
            Route::Gpu => djsugar_infer::litert::Gpu::open(&dir, GPU_PART).map(Core::Gpu),
            Route::Npu => {
                djsugar_asr::npu::set_cool(crate::background::heat() >= crate::background::HOT);
                let opened = djsugar_asr::npu::Part::open(&dir, PART).map(Core::Npu);
                djsugar_asr::npu::take_loads().iter().for_each(|l| crate::note(&format!("beats: {l}")));
                opened
            }
        };
        match opened {
            Ok(core) => {
                crate::note(&format!("beats: Beat This! on {chip}, loaded in {} ms", began.elapsed().as_millis()));
                let part = Arc::new(Part { core, failed: AtomicBool::new(false) });
                (state, ready) = (State::Ready(part.clone()), Some(part as Arc<dyn Chunks>));
                break;
            }
            Err(e) => crate::note(&format!("beats: {chip} would not take Beat This!: {e}")),
        }
    }
    if ready.is_none() {
        crate::note("beats: the CPU finds the beats");
    }
    *lock() = Some(state);
    ready
}

/// Why logits the NPU gave for one chunk cannot be beats, if they cannot: the track then goes on on the CPU.
fn nonsense(beat: &[f32], downbeat: &[f32]) -> Option<&'static str> {
    if beat.len() != CHUNK || downbeat.len() != CHUNK {
        Some("logits of the wrong length")
    } else if !beat.iter().chain(downbeat).all(|x| x.is_finite()) {
        Some("logits that are not numbers")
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
    core: Core,
    /// Set once a chunk failed: later tracks go to the CPU.
    failed: AtomicBool,
}

#[cfg(target_os = "android")]
impl Chunks for Part {
    fn run(&self, mel: &[f32]) -> Result<(Vec<f32>, Vec<f32>), String> {
        // The NPU refuses work behind other apps: wait for the screen rather than lose it to the CPU for good.
        crate::background::pause_while_away("beats");
        // One input, so by position. The GPU's export gives beat, downbeat in that order. The NPU's outputs come
        // renamed output_<k>, k in the source's order, but the part lists them in another order.
        let (got, order) = match &self.core {
            Core::Gpu(g) => (g.run_all(&[(&[1, CHUNK, MELS], mel)]), Ok(Some([0, 1]))),
            Core::Npu(p) => (p.run_all(&[(&[1, CHUNK, MELS], mel)]), p.output_names().map(|n| source_order(&n))),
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
}

/// Only phones have the NPU part.
#[cfg(not(target_os = "android"))]
fn npu() -> Option<Arc<dyn Chunks>> {
    None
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
    let (beats, downbeats) = detect_until(audio, stop)?;
    let (beats, bpm) = in_range(beats, &downbeats, hint.range());
    let fitted = gridfit::fit(&beats, Some(&downbeats), bpm).ok_or("too few beats to fit a grid")?;
    let grid = match tag_tempo(bpm_hint) {
        Some(bpm) => BeatGrid::constant(bpm, fitted.grid.markers()[0].seconds),
        None => fitted.grid,
    };
    analysis.bpm = grid.main_bpm(audio.duration());
    analysis.first_beat = grid.first_beat();
    analysis.grid = grid;
    analysis.grid_unsure = fitted.unsure;
    analysis.neural_beats = true;
    Ok(())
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
    }

    impl Chunks for Stub {
        fn run(&self, mel: &[f32]) -> Result<(Vec<f32>, Vec<f32>), String> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            if self.fail {
                return Err("refused".into());
            }
            let t = Tensor { shape: vec![1, CHUNK, MELS], data: mel.to_vec() };
            let mut out = self.beat.lock().unwrap().run(&[("spectrogram", &t)]).map_err(|e| e.to_string())?;
            let mut take = |n: &str| out.remove(n).map(|t| t.data).ok_or("no output");
            Ok((take("beat")?, take("downbeat")?))
        }
    }

    fn models() -> Option<(Arc<Cpu>, impl Fn(bool) -> Stub)> {
        if std::env::var_os("DJSUGAR_MODELS").is_none()
            || MODELS.iter().any(|(n, _)| crate::separation::model(n).is_none())
        {
            eprintln!("skipped: no Beat This! models in DJSUGAR_MODELS");
            return None;
        }
        let small = crate::separation::model(SMALL)?;
        let stub =
            move |fail| Stub { beat: Mutex::new(RtenRuntime.load_model(&small).unwrap()), calls: 0.into(), fail };
        Some((cpu().unwrap(), stub))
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
        let want = run(&cpu, None, &audio, &|| false).unwrap();
        assert_eq!((want.on_npu, want.on_cpu), (0, 3));
        let npu = stub(false);
        let got = run(&cpu, Some(&npu), &audio, &|| false).unwrap();
        assert_eq!((got.on_npu, got.on_cpu), (3, 0));
        assert_eq!((&got.beats, &got.downbeats), (&want.beats, &want.downbeats));
        assert!(want.beats.len() > 100, "{}", want.beats.len());
        let refused = stub(true);
        let got = run(&cpu, Some(&refused), &audio, &|| false).unwrap();
        assert_eq!(refused.calls.load(Ordering::Relaxed), 1);
        assert_eq!((got.on_npu, got.on_cpu), (0, 3));
        assert_eq!(got.beats, want.beats);
    }

    /// A track let go costs at most the chunk under way, on either path.
    #[test]
    fn stops_within_a_chunk() {
        let Some((cpu, stub)) = models() else { return };
        let audio = synth::render_with(124.0, 0.3, 100.0, 7);
        let npu = stub(false);
        let stop = || npu.calls.load(Ordering::Relaxed) >= 1;
        assert_eq!(run(&cpu, Some(&npu), &audio, &stop).err().as_deref(), Some(STOPPED));
        assert_eq!(npu.calls.load(Ordering::Relaxed), 1);
        let began = Instant::now();
        assert_eq!(run(&cpu, None, &audio, &|| true).err().as_deref(), Some(STOPPED));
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
        let mel = Net { cpu: &cpu.mel, npu: None, stop: &|| false, on_npu: 0, on_cpu: 0 };
        let beat = Net { cpu: &cpu.beat, npu: None, stop: &|| false, on_npu: 0, on_cpu: 0 };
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
