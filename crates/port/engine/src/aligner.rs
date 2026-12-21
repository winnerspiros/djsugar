//! Word times from Qwen3-ForcedAligner (Apache-2.0, run by `djsugar-asr`): it places the
//! lyrics' own words in the sung stretches of the vocals. The model, downloaded when first needed, keeps 7-bit
//! weights.

use djsugar_asr::aligner::{self, Aligner};
pub use djsugar_asr::route::Route;
use djsugar_asr::Plan;

/// The packed aligner: settings, tokenizer and weights in one 737 MB file.
pub const MODELS: [(&str, &str); 1] =
    [("qwen3-forced-aligner-0.6b.bin", "134072d05882c43f29d71c5ca92ea066c1a88ceeb964325e419683a5168e37d4")];

/// The longest sound placed in one pass. The aligner was trained on at most 180 s (its 5000 classes of 80 ms
/// reach further), and beyond that places words seconds off.
const SPAN: f64 = 170.0;
/// NPU pieces fit its fixed shapes ([`djsugar_asr::npu::FRAMES`], [`djsugar_asr::npu::TOKENS`]); longer ones fell
/// back to the CPU for minutes. Each gives way to the next this far before its end, with at most so many words.
const NPU_SPAN: f64 = 30.0;
const NPU_CROWDED: f64 = 8.0;
const NPU_WORDS: usize = 90;
/// Given more words than a piece holds, the aligner crowds the rest into its last stretch, moving the words
/// before them up to about 25 s back: those ending this close to a piece's end are placed again with the next.
const CROWDED: f64 = 50.0;
/// Words given for a piece past their even share by the length of the sound: a piece's singing can be denser.
const SHARE: f64 = 1.5;
const SPARE: usize = 20;
/// A vocal level under this is no singing (as for Whisper).
const VOICE: u8 = 40;
/// Kept around each sung stretch, and the shortest quiet between two that splits them, in seconds.
const PAD: f64 = 0.4;
const GAP: f64 = 1.5;

/// The stretches of `len` samples at `rate` worth listening to, as `(from, to)` sample ranges: those `levels`
/// (`level_rate` a second) mark as sung, widened by [`PAD`] and joined across quiet shorter than [`GAP`].
/// All of it when nothing is known.
fn sung(len: usize, rate: f64, levels: Option<&[u8]>, level_rate: f64) -> Vec<(usize, usize)> {
    let Some(levels) = levels.filter(|l| !l.is_empty()) else { return vec![(0, len)] };
    let to_sample = |i: f64| ((i / level_rate * rate).max(0.0) as usize).min(len);
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let pad = PAD * level_rate;
    let gap = (GAP * rate) as usize;
    let mut i = 0;
    while i < levels.len() {
        if levels[i] < VOICE {
            i += 1;
            continue;
        }
        let start = i;
        while i < levels.len() && levels[i] >= VOICE {
            i += 1;
        }
        let (from, to) = (to_sample(start as f64 - pad), to_sample(i as f64 + pad));
        match spans.last_mut() {
            Some(last) if from < last.1 + gap => last.1 = to,
            _ => spans.push((from, to)),
        }
    }
    spans.retain(|s| s.1 > s.0);
    spans
}

/// Each word's `(start, end)` in seconds, None for one with nothing to place.
pub type Times = Vec<Option<(f64, f64)>>;

/// The aligner `text`'s words go to here: DJ Sugar's own CTC aligner where its parts are on hand
/// ([`ctc_ready`]) and it places the language best, Qwen3-ForcedAligner where its NPU parts are and it learned
/// the language, else none (Whisper follows the words).
pub fn route(text: &str) -> Route {
    usable(djsugar_asr::route::route(text, ctc_ready()), on_npu())
}

/// `route` where Qwen runs only on the NPU (`npu`): on a CPU it took minutes a song, so Whisper follows instead.
fn usable(route: Route, npu: bool) -> Route {
    match route {
        Route::Qwen(_) if !npu => Route::Neither,
        r => r,
    }
}

/// Each of `words`' (start, end) in the track whose vocals are `samples` (mono, 16 kHz), placed by the
/// aligner [`route`] picks; None for a word with nothing to place (punctuation alone). None in all when no aligner
/// can be used here: the words are in a script none knows, or its model can't be had.
pub fn times(
    samples: &[f32],
    levels: Option<&[u8]>,
    level_rate: f64,
    words: &[String],
    going: &dyn Fn() -> bool,
    told: &dyn Fn(i32),
) -> Result<Option<Times>, String> {
    let all: String = words.concat();
    let language = match route(&all) {
        Route::Neither => return Ok(None),
        Route::Ctc => return by_ctc(samples, levels, level_rate, words, going, told),
        // Qwen is told only Japanese, as before: told the others it placed words no better.
        Route::Qwen(l) => {
            if l == "Japanese" {
                "Japanese"
            } else {
                ""
            }
        }
    };
    if let Some(why) = held_back() {
        crate::note(&format!("aligner: left to Whisper, {why}"));
        return Ok(None);
    }
    let Ok(model) = crate::separation::model_or_fetch(MODELS[0].0, &MODELS) else { return Ok(None) };
    let sung = Sung::of(samples, levels, level_rate);
    // Loading it takes most of a gigabyte and the NPU: off the screen the phone may end the whole app for that,
    // music and all, as it did once a song had plain words. The words wait to be seen, as Whisper's do.
    crate::background::pause_while_away("aligner");
    if !going() {
        return Ok(None);
    }
    crate::note(&format!("aligner: {} s of singing", sung.sound.len() / RATE as usize));
    told(5);
    let npu = on_npu();
    let (span, crowded, most) = if npu { (NPU_SPAN, NPU_CROWDED, NPU_WORDS) } else { (SPAN, CROWDED, usize::MAX) };
    let walk = Walk { span, crowded, most };
    let place = |from: usize, to: usize, words: &[String]| {
        let at = std::time::Instant::now();
        let got = place(&model, &sung.sound[from..to], words, language, going);
        crate::note(&format!(
            "aligner: {} s piece, {} words in {} ms",
            (to - from) / RATE as usize,
            words.len(),
            at.elapsed().as_millis()
        ));
        got
    };
    let Some(out) = walk.through(sung.sound.len(), words, going, told, &place)? else { return Ok(None) };
    Ok(Some(out.into_iter().map(|t| t.map(|(s, e)| (sung.track(s), sung.track(e)))).collect()))
}

/// Places the words given in the samples `from..to` of the sung sound: their times from `from`.
type Placer<'a> = dyn Fn(usize, usize, &[String]) -> Result<Option<Times>, String> + 'a;

/// How the sung sound is gone through piece by piece: pieces of at most `span` s, the words ending within `crowded`
/// s of a piece's end placed again with the next, at most `most` words a piece.
struct Walk {
    span: f64,
    crowded: f64,
    most: usize,
}

impl Walk {
    /// Each of `words`' (start, end) in seconds of a sound `len` samples long, `place` placing those given in the
    /// samples `from..to`. Each piece is given its share of the words left and more, and keeps those placed before
    /// its crowded end; the next begins where the last kept word ends. None when stopped or `place` gave none.
    fn through(
        &self,
        len: usize,
        words: &[String],
        going: &dyn Fn() -> bool,
        told: &dyn Fn(i32),
        place: &Placer<'_>,
    ) -> Result<Option<Times>, String> {
        let mut out: Times = Vec::with_capacity(words.len());
        let (mut from, mut next) = (0, 0);
        // Each piece is paced to the heat; the words of the song heard are waited for, so only slowed.
        let mut pace = crate::background::Pace::new("aligner");
        while next < words.len() {
            if !pace.between(crate::background::playing(), going) {
                return Ok(None);
            }
            from = from.min(len.saturating_sub(RATE as usize));
            let to = len.min(from + (self.span * RATE) as usize);
            let left = words.len() - next;
            let share = (left as f64 * (to - from) as f64 / (len - from).max(1) as f64 * SHARE).ceil() as usize;
            // The track's end takes every word left, so the last piece always finishes; on the NPU no more than
            // a piece holds, the rest following in a piece of their own rather than the whole going back to the CPU.
            let end = to == len;
            let last = end && left <= self.most;
            let given = if last { left } else { left.min(share + SPARE).min(self.most) };
            let Some(times) = place(from, to, &words[next..next + given])? else { return Ok(None) };
            let limit = (to - from) as f64 / RATE - self.crowded;
            let kept =
                if end { given } else { times.iter().position(|t| t.is_some_and(|(_, e)| e > limit)).unwrap_or(given) };
            let offset = from as f64 / RATE;
            out.extend(times[..kept].iter().map(|t| t.map(|(s, e)| (s + offset, e + offset))));
            next += kept;
            told((5 + next * 95 / words.len()) as i32);
            from += match times[..kept].iter().rev().find_map(|t| t.map(|(_, e)| e)) {
                Some(end) => (end * RATE) as usize,
                None => ((self.span - self.crowded) * RATE) as usize,
            };
        }
        Ok(Some(out))
    }
}

/// How the names of DJ Sugar's own aligner's parts begin, in the NPU lists.
pub const CTC_PARTS: &str = "ctc.";

/// Where DJ Sugar's own aligner's parts are, once on hand.
static CTC: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Runs the CTC aligner with the parts in `dir` (its letters, a part for the CPU, one for the NPU where the
/// phone has one, one for LiteRT's GPU delegate): the NPU's first, then the GPU's, then the CPU's.
pub fn set_ctc(dir: std::path::PathBuf) {
    let _ = CTC.set(dir);
}

/// Whether the CTC aligner's parts are on hand.
pub fn ctc_ready() -> bool {
    CTC.get().is_some()
}

/// The CTC aligner, loaded once and kept: a few hundred megabytes, against Qwen's gigabyte and more.
static CTC_LOADED: std::sync::Mutex<Option<std::sync::Arc<djsugar_asr::ctc::Aligner>>> = std::sync::Mutex::new(None);

fn ctc_aligner() -> Result<std::sync::Arc<djsugar_asr::ctc::Aligner>, String> {
    let mut slot = CTC_LOADED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(al) = slot.as_ref() {
        return Ok(al.clone());
    }
    let dir = CTC.get().ok_or("no CTC parts")?;
    let began = std::time::Instant::now();
    let al = std::sync::Arc::new(djsugar_asr::ctc::load(dir, &djsugar_infer::backends())?);
    crate::note(&format!("aligner: the CTC model loaded as {al:?} in {} ms", began.elapsed().as_millis()));
    *slot = Some(al.clone());
    Ok(al)
}

/// [`times`] by the CTC aligner: on the separated vocals, scaled by the whole track's level as it was taught.
fn by_ctc(
    samples: &[f32],
    levels: Option<&[u8]>,
    level_rate: f64,
    words: &[String],
    going: &dyn Fn() -> bool,
    told: &dyn Fn(i32),
) -> Result<Option<Times>, String> {
    crate::background::pause_while_away("aligner");
    if !going() {
        return Ok(None);
    }
    let al = ctc_aligner()?;
    let sung = Sung::of(samples, levels, level_rate);
    told(5);
    let at = std::time::Instant::now();
    let e = al.emissions(&sung.sound, djsugar_asr::ctc::level(samples))?;
    crate::note(&format!(
        "aligner: {} s of singing scored by the CTC model in {} ms",
        sung.sound.len() / RATE as usize,
        at.elapsed().as_millis()
    ));
    if !going() {
        return Ok(None);
    }
    let out = lay_ctc(&e, &al.vocab, words)?;
    Ok(Some(out.into_iter().map(|t| t.map(|(s, e)| (sung.track(s), sung.track(e)))).collect()))
}

/// `words`' times in seconds along the CTC aligner's frames `e` of the whole sung sound, laid in one path. In pieces
/// (as Qwen is walked) each was given more words than it held, and a CTC path must lay every letter it is given: the
/// words were squeezed into a piece instead of crowding its end, and drifted further with each.
fn lay_ctc(
    e: &djsugar_asr::ctc::Emissions,
    vocab: &djsugar_asr::ctc::Vocab,
    words: &[String],
) -> Result<Times, String> {
    djsugar_asr::ctc::place(e, vocab, words)
}

/// Memory the phone must have free beyond the model's file before it is loaded: its weights take about the file's
/// size, its pieces and the NPU's graphs the rest.
const HEADROOM: u64 = 1 << 30;

/// The file kept while the aligner loads, gone once it has: still there at the next start, the app ended while
/// loading it (a fault in the NPU's libraries or the phone reclaiming the memory, neither of which leaves a word).
/// It names the version, so a newer one tries again.
fn loading_mark() -> Option<std::path::PathBuf> {
    crate::cache::models_dir().map(|d| d.join("aligner.loading"))
}

/// Why the aligner is not to be loaded now, if it isn't: it ended the app while loading in this version, or the
/// phone has too little memory free for it.
fn held_back() -> Option<String> {
    if loaded() {
        return None;
    }
    let mark = loading_mark().and_then(|m| std::fs::read_to_string(m).ok());
    if mark.as_deref() == Some(env!("CARGO_PKG_VERSION")) {
        return Some("the app ended while loading it last time".into());
    }
    let size = crate::separation::model(MODELS[0].0).and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
    match free_memory() {
        Some(free) if free < size + HEADROOM => {
            Some(format!("{} MB free of the {} MB it needs", free >> 20, (size + HEADROOM) >> 20))
        }
        _ => None,
    }
}

/// The memory the system can give without swapping, in bytes, where it says.
fn free_memory() -> Option<u64> {
    available(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// `MemAvailable` from the text of `/proc/meminfo`, in bytes.
fn available(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    Some(line.trim().trim_end_matches("kB").trim().parse::<u64>().ok()? << 10)
}

/// Whether the aligner's thread is up with its model, so no more memory is asked for it.
fn loaded() -> bool {
    ear().is_some()
}

/// The sample rate the models listen at.
const RATE: f64 = djsugar_asr::features::RATE as f64;

/// Half the fast cores: the audio, the screen and the phone keep the rest. With all but one taken, a deck's audio
/// ran ten times past its time and the phone's other apps were starved.
fn threads() -> usize {
    (Plan::for_device(&djsugar_asr::device::Device::probe()).threads / 2).max(1)
}

/// A piece to place: its sound, the aligner's words, and where to send each word's (start, end).
type Ask = (Vec<f32>, Vec<String>, std::sync::mpsc::Sender<Result<Vec<(f64, f64)>, String>>);

/// How long the loaded aligner waits for the next song before letting its memory go.
const KEPT: std::time::Duration = std::time::Duration::from_secs(300);
/// How long it waits once the app is off the screen: its gigabyte and more is what the phone ends the app for.
const KEPT_AWAY: std::time::Duration = std::time::Duration::from_secs(10);
/// How often the idle aligner looks whether to let go.
const LOOK: std::time::Duration = std::time::Duration::from_secs(1);

/// Songs that wait for their words now, and when the last such wait ended.
static NEEDS: std::sync::Mutex<(usize, Option<std::time::Instant>)> = std::sync::Mutex::new((0, None));

/// Held while a song waits for its words or is due next: the aligner is kept until `KEPT_AWAY` after the last
/// one goes, so music played from the notification does not reload it for every song.
pub struct Need;

/// Says a song waits for its words, or one with words to time is due within the line-up.
pub fn need() -> Need {
    NEEDS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0 += 1;
    Need
}

impl Drop for Need {
    fn drop(&mut self) {
        let mut needs = NEEDS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        needs.0 = needs.0.saturating_sub(1);
        needs.1 = Some(std::time::Instant::now());
    }
}

/// How long ago the last song needed the aligner: zero while one does, None if none ever did.
fn needed_ago() -> Option<std::time::Duration> {
    let needs = NEEDS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if needs.0 > 0 {
        Some(std::time::Duration::ZERO)
    } else {
        needs.1.map(|t| t.elapsed())
    }
}

/// Why the aligner, idle `idle`, lets its memory go now, or None to keep it. `needed` is how long ago a song last
/// waited for its words (zero while one does).
fn let_go(idle: std::time::Duration, away: bool, needed: Option<std::time::Duration>) -> Option<&'static str> {
    if idle >= KEPT {
        Some("no song came for it")
    } else if away && idle >= KEPT_AWAY && needed.is_none_or(|n| n >= KEPT_AWAY) {
        Some("the app went to the background")
    } else {
        None
    }
}

/// The aligner's own thread, which loads the model once and keeps it between songs: loading takes seconds, and
/// the model can't move between threads. Started on first use, gone after [`KEPT`] idle.
static EAR: std::sync::Mutex<Option<std::sync::mpsc::Sender<Ask>>> = std::sync::Mutex::new(None);

fn ear() -> std::sync::MutexGuard<'static, Option<std::sync::mpsc::Sender<Ask>>> {
    EAR.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Places `pieces` in `sound` on the aligner's thread, starting it if need be.
fn align(model: &std::path::Path, sound: &[f32], pieces: Vec<String>) -> Result<Vec<(f64, f64)>, String> {
    let (give, got) = std::sync::mpsc::channel();
    let mut ask: Ask = (sound.to_vec(), pieces, give);
    for _ in 0..2 {
        let mut slot = ear();
        let sender = slot.get_or_insert_with(|| start_ear(model.to_owned()));
        match sender.send(ask) {
            Ok(()) => {
                drop(slot);
                return got.recv().map_err(|_| "the aligner stopped".to_owned())?;
            }
            // The thread had just let go: start another.
            Err(std::sync::mpsc::SendError(back)) => {
                ask = back;
                *slot = None;
            }
        }
    }
    Err("the aligner would not start".into())
}

/// Where the parts and runtime for this phone's NPU are, once the app has them.
static NPU: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Whether this phone's NPU parts are on hand: the aligner then runs there, at almost no cost to the CPU. Without
/// them it is not run at all (on a CPU it took minutes a song); Whisper follows the words instead.
pub fn on_npu() -> bool {
    cfg!(target_os = "android") && NPU.get().is_some()
}

/// Runs the aligner on the NPU, with what is in `dir`, from the next time it loads.
pub fn set_npu(dir: std::path::PathBuf) {
    // The NPU side finds its half of QNN here.
    std::env::set_var("ADSP_LIBRARY_PATH", &dir);
    // On the NPU the aligner leaves the GPU alone, so it is not woken and measured for nothing.
    djsugar_asr::gpu::set_enabled(false);
    let _ = NPU.set(dir);
}

fn start_ear(model: std::path::PathBuf) -> std::sync::mpsc::Sender<Ask> {
    let (give, asks) = std::sync::mpsc::channel::<Ask>();
    let spawned = std::thread::Builder::new().name("aligner".into()).spawn(move || {
        crate::background::lower_priority();
        djsugar_asr::on_thread_start(crate::background::lower_priority);
        crate::background::wait_for_first_song("aligner");
        let began = std::time::Instant::now();
        // Loading onto the NPU stalls the phone for a moment now and then: the sound is queued deep meanwhile.
        let busy = crate::output::heavy();
        let mark = loading_mark();
        if let Some(m) = &mark {
            let _ = std::fs::write(m, env!("CARGO_PKG_VERSION"));
        }
        crate::note("aligner: loading");
        // Bound for the NPU, the networks' weights stay in the file: nothing runs them on the CPU.
        let loaded = std::panic::catch_unwind(|| Aligner::load(&model, threads(), NPU.get().is_none()))
            .map_err(|_| "the aligner crashed".to_owned())
            .and_then(|r| r);
        crate::note(&format!("aligner: tokenizer and tables read in {} ms", began.elapsed().as_millis()));
        #[cfg(target_os = "android")]
        let loaded = loaded.and_then(|mut al| {
            if let Some(dir) = NPU.get() {
                let at = std::time::Instant::now();
                crate::note("aligner: onto the NPU");
                djsugar_asr::npu::set_cool(crate::background::heat() >= crate::background::HOT);
                let put = al.use_npu(dir).map_err(|e| format!("the NPU would not take it: {e}"));
                djsugar_asr::npu::take_loads().iter().for_each(|l| crate::note(&format!("aligner: {l}")));
                put?;
                crate::note(&format!("aligner: onto the NPU in {} ms", at.elapsed().as_millis()));
            }
            Ok(al)
        });
        if let Some(m) = &mark {
            let _ = std::fs::remove_file(m);
        }
        let on = match &loaded {
            Ok(al) if al.on_npu() => "the NPU".to_owned(),
            _ => djsugar_asr::gpu::get().map_or("the CPU".to_owned(), |g| g.name.clone()),
        };
        if let Some(m) = djsugar_asr::gpu::MEASURED.get() {
            crate::note(&format!("gpu measured, {m}"));
        }
        crate::note(&format!("aligner: loaded on {on} in {} ms, kept for the next song", began.elapsed().as_millis()));
        drop(busy);
        let mut idle = std::time::Instant::now();
        loop {
            let ask = match asks.recv_timeout(LOOK) {
                Ok(ask) => ask,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let why = let_go(idle.elapsed(), crate::background::away(), needed_ago());
                    let Some(why) = why else { continue };
                    // Gone from the slot before the last look, so nothing is asked of a thread that has left.
                    let mut slot = ear();
                    match asks.try_recv() {
                        Ok(ask) => ask,
                        Err(_) => {
                            *slot = None;
                            crate::note(&format!(
                                "aligner: its memory let go after {} s idle, {why}",
                                idle.elapsed().as_secs()
                            ));
                            return;
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            };
            let (sound, pieces, answer) = ask;
            let _busy = crate::output::heavy();
            let placed = match &loaded {
                Ok(ear) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ear.align(&sound, &pieces)))
                    .map_err(|_| "the aligner crashed".to_owned())
                    .and_then(|r| r)
                    .map(|p| p.iter().map(|w| (w.start, w.end)).collect()),
                Err(e) => Err(e.clone()),
            };
            let _ = answer.send(placed);
            idle = std::time::Instant::now();
            if loaded.is_err() {
                *ear() = None;
                return;
            }
        }
    });
    if spawned.is_err() {
        crate::note("aligner: no thread to run on");
    }
    give
}

/// Each of `words`' (start, end) in `sound`, in seconds; None in all when the aligner gave out or was stopped.
fn place(
    model: &std::path::Path,
    sound: &[f32],
    words: &[String],
    language: &str,
    going: &dyn Fn() -> bool,
) -> Result<Option<Times>, String> {
    // The aligner's own words: punctuation off, CJK split by character, each owned by its written word.
    let mut pieces = Vec::new();
    let mut owner = Vec::new();
    for (i, w) in words.iter().enumerate() {
        for p in aligner::words(w, language) {
            pieces.push(aligner::romanize(&p));
            owner.push(i);
        }
    }
    if pieces.is_empty() || !going() {
        return Ok(None);
    }
    let placed = align(model, sound, pieces)?;
    if placed.len() != owner.len() || !going() {
        return Ok(None);
    }
    let mut out: Times = vec![None; words.len()];
    for (&(start, end), &i) in placed.iter().zip(&owner) {
        out[i] = Some(match out[i] {
            Some((s, e)) => (s.min(start), e.max(end)),
            None => (start, end.max(start)),
        });
    }
    Ok(Some(out))
}

/// The sung stretches of a track, end to end, and where each began in it.
struct Sung {
    sound: Vec<f32>,
    /// `(sample in sound, sample in the track)` where each stretch starts.
    starts: Vec<(usize, usize)>,
}

impl Sung {
    fn of(samples: &[f32], levels: Option<&[u8]>, level_rate: f64) -> Self {
        let spans = sung(samples.len(), RATE, levels, level_rate);
        let mut sound = Vec::with_capacity(spans.iter().map(|s| s.1 - s.0).sum());
        let mut starts = Vec::with_capacity(spans.len());
        for &(from, to) in &spans {
            starts.push((sound.len(), from));
            sound.extend_from_slice(&samples[from..to]);
        }
        Sung { sound, starts }
    }

    /// A time in [`Sung::sound`], in seconds, as a time in the track.
    fn track(&self, t: f64) -> f64 {
        let at = (t * RATE) as usize;
        let i = self.starts.partition_point(|s| s.0 <= at).saturating_sub(1);
        let (cut, from) = self.starts.get(i).copied().unwrap_or((0, 0));
        (from + at.saturating_sub(cut)) as f64 / RATE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_idle_aligner_lets_its_memory_go_soon_once_the_app_is_away() {
        let s = std::time::Duration::from_secs;
        assert_eq!(let_go(s(60), false, None), None, "kept for the next song while on screen");
        assert_eq!(let_go(s(5), true, None), None, "a glance at another app keeps it");
        assert_eq!(let_go(s(10), true, None), Some("the app went to the background"));
        assert_eq!(let_go(s(300), false, None), Some("no song came for it"));
    }

    #[test]
    fn the_aligner_is_kept_away_while_a_song_waits_for_its_words() {
        let s = std::time::Duration::from_secs;
        assert_eq!(let_go(s(60), true, Some(s(0))), None, "a song waits for its words now");
        assert_eq!(let_go(s(60), true, Some(s(9))), None, "one waited a moment ago");
        assert_eq!(let_go(s(60), true, Some(s(10))), Some("the app went to the background"));
        assert_eq!(let_go(s(300), true, Some(s(0))), Some("no song came for it"));
    }

    #[test]
    fn reads_the_free_memory() {
        let meminfo = "MemTotal:       11554320 kB\nMemFree:          301234 kB\nMemAvailable:    2048000 kB\n";
        assert_eq!(available(meminfo), Some(2048000 << 10));
        assert_eq!(available("MemTotal: 1 kB\n"), None);
    }

    #[test]
    fn qwen_is_routed_to_only_on_the_npu_and_the_own_aligner_anywhere() {
        assert_eq!(usable(Route::Qwen("Korean"), true), Route::Qwen("Korean"));
        assert_eq!(usable(Route::Qwen("Korean"), false), Route::Neither);
        assert_eq!(usable(Route::Ctc, false), Route::Ctc);
        assert_eq!(usable(Route::Neither, true), Route::Neither);
    }

    #[test]
    fn listens_to_the_sung_stretches() {
        // 10 levels a second, 100 samples a second: sung 1.0-2.0 s and 2.5-3.0 s (joined), and 6.0-7.0 s.
        let mut levels = vec![0u8; 100];
        levels[10..20].fill(200);
        levels[25..30].fill(200);
        levels[60..70].fill(200);
        assert_eq!(sung(1000, 100.0, Some(&levels), 10.0), [(60, 340), (560, 740)]);
        assert_eq!(sung(1000, 100.0, None, 10.0), [(0, 1000)]);
    }

    #[test]
    fn the_ctc_aligner_keeps_each_word_where_it_is_sung_through_a_long_song() {
        // 150 s of frames, a word "ab" sung every 1.5 s: each must start where it is heard, not squeezed into the
        // first minute with the words given to it past those sung there.
        let letters = ["<blank>", "a", "b"];
        let vocab = djsugar_asr::ctc::Vocab::new(&letters);
        let step = djsugar_asr::ctc::STRIDE as f64 / RATE;
        let frames = (150.0 / step) as usize;
        let mut rows = vec![-20.0f32; frames * 3];
        let mut starts = Vec::new();
        for t in 0..frames {
            rows[t * 3] = 0.0;
        }
        for k in 0..100 {
            let f = (k as f64 * 1.5 / step) as usize;
            starts.push(f as f64 * step);
            for (i, c) in [1usize, 2].into_iter().enumerate() {
                rows[(f + i) * 3] = -20.0;
                rows[(f + i) * 3 + c] = 0.0;
            }
        }
        let e = djsugar_asr::ctc::Emissions { classes: 3, rows, step };
        let words = vec!["ab".to_string(); 100];
        let got = lay_ctc(&e, &vocab, &words).unwrap();
        let off: Vec<(usize, f64)> = got
            .iter()
            .zip(&starts)
            .enumerate()
            .filter_map(|(k, (t, s))| t.map(|t| (k, t.0 - s)).filter(|(_, d)| d.abs() > 0.05))
            .collect();
        assert!(off.is_empty(), "words placed off where they are sung: {off:?}");
    }

    #[test]
    fn finds_track_times_from_the_sung_sound() {
        let r = RATE as usize;
        let sung = Sung { sound: vec![0.5; 7 * r], starts: vec![(0, 0), (3 * r, 10 * r)] };
        assert!((sung.track(4.0) - 11.0).abs() < 1e-9);
    }
}
