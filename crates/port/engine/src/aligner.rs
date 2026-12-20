//! Word times from Qwen3-ForcedAligner (Apache-2.0, run by `djsugar-asr`): it places the
//! lyrics' own words in the sung stretches of the vocals. The model, downloaded when first needed, keeps 7-bit
//! weights.

use djsugar_asr::aligner::{self, Aligner};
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

/// Whether `text` is in the scripts the aligner learned (Latin, Cyrillic, Han, kana, Hangul) or in Greek, which
/// it is given in Latin letters: at least nine letters in ten. Other scripts (Georgian, Arabic, Hebrew, the
/// Indian ones, Thai) are left to Whisper.
pub fn covers(text: &str) -> bool {
    let (mut letters, mut known) = (0usize, 0usize);
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        letters += 1;
        let u = u32::from(c);
        if matches!(u,
            0x41..=0x24F | 0x1E00..=0x1EFF // Latin
            | 0x400..=0x52F                // Cyrillic
            | 0x370..=0x3FF | 0x1F00..=0x1FFF // Greek
            | 0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F // kana
            | 0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF // Hangul
            | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2CEAF // Han
        ) {
            known += 1;
        }
    }
    letters > 0 && known * 10 >= letters * 9
}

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

/// Each of `words`' (start, end) in the track whose vocals are `samples` (mono, 16 kHz), placed by the
/// aligner; None for a word with nothing to place (punctuation alone). None in all when the aligner can't be
/// used here: the words are in a script it doesn't know, or its model can't be had.
pub fn times(
    samples: &[f32],
    levels: Option<&[u8]>,
    level_rate: f64,
    words: &[String],
    going: &dyn Fn() -> bool,
    told: &dyn Fn(i32),
) -> Result<Option<Times>, String> {
    let all: String = words.concat();
    if !covers(&all) {
        return Ok(None);
    }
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
    let japanese = all.chars().any(|c| matches!(u32::from(c), 0x3040..=0x30FF));
    let language = if japanese { "Japanese" } else { "" };
    crate::note(&format!("aligner: {} s of singing", sung.sound.len() / RATE as usize));
    told(5);
    let npu = on_npu();
    let (span, crowded, most) = if npu { (NPU_SPAN, NPU_CROWDED, NPU_WORDS) } else { (SPAN, CROWDED, usize::MAX) };
    // Piece by piece: each is given its share of the words left and more, and keeps those placed before its
    // crowded end; the next begins where the last kept word ends.
    let len = sung.sound.len();
    let mut out: Times = Vec::with_capacity(words.len());
    let (mut from, mut next) = (0, 0);
    // Each piece is paced to the heat; the words of the song heard are waited for, so only slowed.
    let mut pace = crate::background::Pace::new("aligner");
    while next < words.len() {
        if !pace.between(crate::background::playing(), going) {
            return Ok(None);
        }
        from = from.min(len.saturating_sub(RATE as usize));
        let to = len.min(from + (span * RATE) as usize);
        let left = words.len() - next;
        let share = (left as f64 * (to - from) as f64 / (len - from).max(1) as f64 * SHARE).ceil() as usize;
        // The track's end takes every word left, so the last piece always finishes; on the NPU no more than a
        // piece holds, the rest following in a piece of their own rather than the whole going back to the CPU.
        let end = to == len;
        let last = end && left <= most;
        let given = if last { left } else { left.min(share + SPARE).min(most) };
        let at = std::time::Instant::now();
        let Some(times) = place(&model, &sung.sound[from..to], &words[next..next + given], language, going)? else {
            return Ok(None);
        };
        crate::note(&format!(
            "aligner: {} s piece, {given} words in {} ms",
            (to - from) / RATE as usize,
            at.elapsed().as_millis()
        ));
        let limit = (to - from) as f64 / RATE - crowded;
        let kept =
            if end { given } else { times.iter().position(|t| t.is_some_and(|(_, e)| e > limit)).unwrap_or(given) };
        let offset = from as f64 / RATE;
        out.extend(times[..kept].iter().map(|t| t.map(|(s, e)| (sung.track(s + offset), sung.track(e + offset)))));
        next += kept;
        told((5 + next * 95 / words.len()) as i32);
        from += match times[..kept].iter().rev().find_map(|t| t.map(|(_, e)| e)) {
            Some(end) => (end * RATE) as usize,
            None => ((span - crowded) * RATE) as usize,
        };
    }
    Ok(Some(out))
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
    fn knows_its_scripts() {
        assert!(covers("Twinkle twinkle little star"));
        assert!(covers("Привет мир"));
        assert!(covers("我爱你 사랑해 あいしてる"));
        assert!(!covers("გამარჯობა მსოფლიო"));
        assert!(covers("Καλημέρα κόσμε"));
        assert!(!covers("...!"));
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
    fn finds_track_times_from_the_sung_sound() {
        let r = RATE as usize;
        let sung = Sung { sound: vec![0.5; 7 * r], starts: vec![(0, 0), (3 * r, 10 * r)] };
        assert!((sung.track(4.0) - 11.0).abs() < 1e-9);
    }
}
