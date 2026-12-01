//! Words from Qwen3-ASR and Qwen3-ForcedAligner (Apache-2.0, run by `djsugar-asr`): the aligner places the
//! lyrics' own words in the sung stretches of the vocals; a track without lyrics is first written down by the
//! recognizer. The models, downloaded when first needed, keep 7-bit weights (the small recognizer 8).

use djsugar_asr::aligner::{self, Aligner};
use djsugar_asr::{Plan, Recognizer, Size};

use crate::word_timing::Heard;

/// The packed aligner: settings, tokenizer and weights in one 737 MB file.
pub const MODELS: [(&str, &str); 1] =
    [("qwen3-forced-aligner-0.6b.bin", "134072d05882c43f29d71c5ca92ea066c1a88ceeb964325e419683a5168e37d4")];

/// The packed recognizers: Qwen3-ASR-1.7B (1.79 GB, 7-bit weights) where the machine can hold and run it, else
/// the 0.6B (0.79 GB, 8-bit).
pub const RECOGNIZERS: [(&str, &str); 2] = [
    ("qwen3-asr-1.7b.bin", "a4499884c92e154a48fe1bc1834bc507b6830bd5e6a77eb6453c2878b7ac296d"),
    ("qwen3-asr-0.6b.bin", "13f8a59e63f4fb02b3ad9c701bff31c81253bd382fb881883fbbb2b0d3129563"),
];

/// The longest sound placed in one pass. The aligner was trained on at most 180 s (its 5000 classes of 80 ms
/// reach further), and beyond that places words seconds off.
const SPAN: f64 = 170.0;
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
/// The longest sound written down at once, in seconds: the recognizer's work grows with the square of it.
const PIECE: f64 = 30.0;
/// Where a stretch longer than that is cut: at its quietest tenth of a second in the last this many seconds.
const CUT_SEARCH: f64 = 10.0;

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
    let Ok(model) = crate::separation::model_or_fetch(MODELS[0].0, &MODELS) else { return Ok(None) };
    let sung = Sung::of(samples, levels, level_rate);
    if !going() {
        return Ok(None);
    }
    let japanese = all.chars().any(|c| matches!(u32::from(c), 0x3040..=0x30FF));
    let language = if japanese { "Japanese" } else { "" };
    crate::note(&format!("aligner: {} s of singing", sung.sound.len() / RATE as usize));
    told(5);
    // Piece by piece: each is given its share of the words left and more, and keeps those placed before its
    // crowded end; the next begins where the last kept word ends.
    let len = sung.sound.len();
    let mut out: Times = Vec::with_capacity(words.len());
    let (mut from, mut next) = (0, 0);
    while next < words.len() {
        from = from.min(len.saturating_sub(RATE as usize));
        let to = len.min(from + (SPAN * RATE) as usize);
        let last = to == len;
        let left = words.len() - next;
        let share = (left as f64 * (to - from) as f64 / (len - from).max(1) as f64 * SHARE).ceil() as usize;
        let given = if last { left } else { left.min(share + SPARE) };
        let at = std::time::Instant::now();
        let Some(times) = place(&model, &sung.sound[from..to], &words[next..next + given], language, going)? else {
            return Ok(None);
        };
        crate::note(&format!(
            "aligner: {} s piece, {given} words in {} ms",
            (to - from) / RATE as usize,
            at.elapsed().as_millis()
        ));
        let limit = (to - from) as f64 / RATE - CROWDED;
        let kept =
            if last { given } else { times.iter().position(|t| t.is_some_and(|(_, e)| e > limit)).unwrap_or(given) };
        let offset = from as f64 / RATE;
        out.extend(times[..kept].iter().map(|t| t.map(|(s, e)| (sung.track(s + offset), sung.track(e + offset)))));
        next += kept;
        told((5 + next * 95 / words.len()) as i32);
        from += match times[..kept].iter().rev().find_map(|t| t.map(|(_, e)| e)) {
            Some(end) => (end * RATE) as usize,
            None => ((SPAN - CROWDED) * RATE) as usize,
        };
    }
    Ok(Some(out))
}

/// The sample rate the models listen at.
const RATE: f64 = djsugar_asr::features::RATE as f64;

/// Every fast core but one: that one stays with the audio and the screen, which dropped out when all were taken.
fn threads() -> usize {
    Plan::for_device(&djsugar_asr::device::Device::probe()).threads.saturating_sub(1).max(1)
}

/// A piece to place: its sound, the aligner's words, and where to send each word's (start, end).
type Ask = (Vec<f32>, Vec<String>, std::sync::mpsc::Sender<Result<Vec<(f64, f64)>, String>>);

/// How long the loaded aligner waits for the next song before letting its memory go.
const KEPT: std::time::Duration = std::time::Duration::from_secs(300);

/// The aligner's own thread, which loads the model once and keeps it between songs: loading takes seconds, and
/// the model can't move between threads. Started on first use, gone after [`KEPT`] idle.
static EAR: std::sync::Mutex<Option<std::sync::mpsc::Sender<Ask>>> = std::sync::Mutex::new(None);

fn ear() -> std::sync::MutexGuard<'static, Option<std::sync::mpsc::Sender<Ask>>> {
    EAR.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Starts loading the aligner, if its model is here, so it is ready by the time a song's words are found.
pub fn warm() {
    if let Some(model) = crate::separation::model(MODELS[0].0) {
        ear().get_or_insert_with(|| start_ear(model));
    }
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

/// Runs the aligner on the NPU, with what is in `dir`, from the next time it loads.
pub fn set_npu(dir: std::path::PathBuf) {
    // The NPU side finds its half of QNN here.
    std::env::set_var("ADSP_LIBRARY_PATH", &dir);
    #[cfg(target_os = "android")]
    if dir.join("scnet.onnx").exists() {
        crate::separation::scnet_on_npu(&dir);
    }
    let _ = NPU.set(dir);
}

fn start_ear(model: std::path::PathBuf) -> std::sync::mpsc::Sender<Ask> {
    let (give, asks) = std::sync::mpsc::channel::<Ask>();
    let spawned = std::thread::Builder::new().name("aligner".into()).spawn(move || {
        crate::background::lower_priority();
        djsugar_asr::on_thread_start(crate::background::lower_priority);
        let began = std::time::Instant::now();
        let loaded = std::panic::catch_unwind(|| Aligner::load(&model, threads()))
            .map_err(|_| "the aligner crashed".to_owned())
            .and_then(|r| r);
        #[cfg(target_os = "android")]
        let loaded = loaded.map(|mut al| {
            if let Some(dir) = NPU.get() {
                if let Err(e) = al.use_npu(dir) {
                    crate::note(&format!("aligner: the NPU would not take it: {e}"));
                }
            }
            al
        });
        let on = match &loaded {
            Ok(al) if al.on_npu() => "the NPU".to_owned(),
            _ => djsugar_asr::gpu::get().map_or("the CPU".to_owned(), |g| g.name.clone()),
        };
        if let Some(m) = djsugar_asr::gpu::MEASURED.get() {
            crate::note(&format!("gpu measured, {m}"));
        }
        crate::note(&format!("aligner: loaded on {on} in {} ms, kept for the next song", began.elapsed().as_millis()));
        loop {
            let ask = match asks.recv_timeout(KEPT) {
                Ok(ask) => ask,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    // Gone from the slot before the last look, so nothing is asked of a thread that has left.
                    let mut slot = ear();
                    match asks.try_recv() {
                        Ok(ask) => ask,
                        Err(_) => {
                            *slot = None;
                            return;
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            };
            let (sound, pieces, answer) = ask;
            let placed = match &loaded {
                Ok(ear) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ear.align(&sound, &pieces)))
                    .map(|p| p.iter().map(|w| (w.start, w.end)).collect())
                    .map_err(|_| "the aligner crashed".to_owned()),
                Err(e) => Err(e.clone()),
            };
            if let Some(why) = loaded.as_ref().ok().and_then(Aligner::npu_fault) {
                crate::note(&format!("aligner: a piece went back to the CPU: {why}"));
            }
            let _ = answer.send(placed);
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

    /// The sound in pieces of at most `longest` samples, cut where one stretch ends and the next begins, or
    /// in a stretch too long for that at its quietest tenth of a second near the limit.
    fn pieces(&self, longest: usize) -> Vec<std::ops::Range<usize>> {
        let len = self.sound.len();
        let mut out = Vec::new();
        let mut from = 0;
        while len - from > longest {
            let limit = from + longest;
            let mut joins = self.starts.iter().map(|s| s.0).filter(|&c| c > from + longest / 2 && c <= limit);
            let to = joins.next_back().unwrap_or_else(|| {
                quietest(&self.sound, limit.saturating_sub((CUT_SEARCH * RATE) as usize).max(from + 1), limit)
            });
            out.push(from..to);
            from = to;
        }
        if from < len {
            out.push(from..len);
        }
        out
    }
}

/// Where in `sound[from..to]` its quietest tenth of a second starts.
fn quietest(sound: &[f32], from: usize, to: usize) -> usize {
    let win = (RATE / 10.0) as usize;
    if to < from + win {
        return to;
    }
    let mut energy: f32 = sound[from..from + win].iter().map(|v| v * v).sum();
    let (mut best, mut at) = (energy, from);
    for i in from + 1..=to - win {
        energy += sound[i + win - 1].powi(2) - sound[i - 1].powi(2);
        if energy < best {
            (best, at) = (energy, i);
        }
    }
    at + win / 2
}

/// The words sung in the track whose vocals are `samples` (mono, 16 kHz), written down by Qwen3-ASR in the
/// stretches `levels` mark as sung and placed by the aligner. None when they can't be had this way: the models
/// can't be, or the singing is in a language the aligner doesn't know. `told` hears how far along it is, 0 to 100.
pub fn write_down(
    samples: &[f32],
    levels: Option<&[u8]>,
    level_rate: f64,
    going: &(dyn Fn() -> bool + Sync),
    told: &dyn Fn(i32),
) -> Result<Option<Vec<Heard>>, String> {
    let plan = Plan::for_device(&djsugar_asr::device::Device::probe());
    let (Ok(recognizer), Ok(model)) = (
        crate::separation::model_or_fetch(recognizer(&plan), &RECOGNIZERS),
        crate::separation::model_or_fetch(MODELS[0].0, &MODELS),
    ) else {
        return Ok(None);
    };
    let sung = Sung::of(samples, levels, level_rate);
    let pieces = sung.pieces((PIECE * RATE) as usize);
    // Written down first, then placed: the two models are never in memory together.
    let mut said = Vec::with_capacity(pieces.len());
    {
        djsugar_asr::on_thread_start(crate::background::lower_priority);
        let began = std::time::Instant::now();
        let ear = std::panic::catch_unwind(|| Recognizer::load(&recognizer, threads()))
            .map_err(|_| "the recognizer crashed")??;
        crate::note(&format!(
            "recognizer: {ear:?} loaded in {} ms, {} pieces",
            began.elapsed().as_millis(),
            pieces.len()
        ));
        for (n, piece) in pieces.iter().enumerate() {
            let heard = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ear.transcribe(&sung.sound[piece.clone()], None, &|| !going())
            }))
            .map_err(|_| "the recognizer crashed")?;
            if !going() {
                return Ok(None);
            }
            crate::note(&format!("recognizer: piece {} heard as {} in {:?}", n + 1, heard.language, heard.took));
            said.push(heard);
            told(((n + 1) * 70 / pieces.len()) as i32);
        }
    }
    let known =
        |l: &str| l.eq_ignore_ascii_case("Greek") || aligner::LANGUAGES.iter().any(|k| k.eq_ignore_ascii_case(l));
    if said.iter().any(|t| !t.text.is_empty() && (!known(&t.language) || !covers(&t.text))) {
        return Ok(None);
    }
    let mut out = Vec::new();
    for (n, (piece, heard)) in pieces.iter().zip(&said).enumerate() {
        let words = written(&heard.text, &heard.language);
        if words.is_empty() {
            continue;
        }
        let plain: Vec<String> = words.iter().map(|w| w.trim().to_owned()).collect();
        let Some(times) = place(&model, &sung.sound[piece.clone()], &plain, &heard.language, going)? else {
            return Ok(None);
        };
        let offset = piece.start as f64 / RATE;
        for (text, t) in words.into_iter().zip(times) {
            let Some((start, end)) = t else { continue };
            out.push(Heard { start: sung.track(start + offset), end: sung.track(end + offset), text, opens: false });
        }
        told(70 + ((n + 1) * 30 / pieces.len()) as i32);
    }
    Ok(Some(out))
}

/// The recognizer file for this machine.
pub fn recognizer(plan: &Plan) -> &'static str {
    // The 0.6B: twice as quick as the 1.7B and nearly as right on songs (2 words wrong in 158 against 1), and a
    // gigabyte less to download. The 1.7B stays for machines that would run it as fast.
    let quick = plan.size == Size::Large && plan.threads >= 8;
    RECOGNIZERS[usize::from(!quick)].0
}

/// The words of a transcript as they are written, each with the space before it: split at spaces, and in
/// Chinese and Japanese, where words aren't spaced, by character (punctuation kept with the one before).
fn written(text: &str, language: &str) -> Vec<String> {
    let japanese = language.eq_ignore_ascii_case("japanese");
    let unspaced = |c: char| {
        matches!(u32::from(c), 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2CEAF)
            || (japanese && matches!(u32::from(c), 0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F))
    };
    let mut out: Vec<String> = Vec::new();
    for seg in text.split_whitespace() {
        let mut word = String::from(" ");
        for c in seg.chars() {
            if unspaced(c) && word.trim().chars().any(char::is_alphanumeric) {
                out.push(std::mem::take(&mut word));
            }
            word.push(c);
        }
        if word.trim().chars().any(char::is_alphanumeric) {
            out.push(word);
        } else if let Some(last) = out.last_mut() {
            last.push_str(&word);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn cuts_where_stretches_meet_or_it_is_quiet() {
        let r = RATE as usize;
        // Stretches of 3 s and 4 s: a 5 s piece ends where the first does.
        let sung = Sung { sound: vec![0.5; 7 * r], starts: vec![(0, 0), (3 * r, 10 * r)] };
        assert_eq!(sung.pieces(5 * r), [0..3 * r, 3 * r..7 * r]);
        assert!((sung.track(4.0) - 11.0).abs() < 1e-9);
        // One 7 s stretch, quiet at 4.0-4.1 s: cut in the middle of the quiet.
        let mut sound = vec![0.5; 7 * r];
        sound[4 * r..4 * r + r / 10].fill(0.0);
        let one = Sung { sound, starts: vec![(0, 0)] };
        assert_eq!(one.pieces(5 * r), [0..4 * r + r / 20, 4 * r + r / 20..7 * r]);
    }

    #[test]
    fn keeps_words_as_written() {
        assert_eq!(written("Hello, world - again!", "English"), [" Hello,", " world -", " again!"]);
        assert_eq!(written("我爱你。", "Chinese"), [" 我", "爱", "你。"]);
        assert_eq!(written("あいしてる", "Japanese"), [" あ", "い", "し", "て", "る"]);
    }
}
