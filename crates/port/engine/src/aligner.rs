//! Word times from DJ Sugar's own CTC aligner (run by `djsugar-asr`): it places the lyrics' own words in the sung
//! stretches of the vocals.

pub use djsugar_asr::route::Route;

/// A vocal level under this is no singing.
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

/// Words as the aligner laid them: each one's [`Times`], and how sure it is of each (0 to 1, None where nothing
/// was placed; see [`djsugar_asr::ctc::place_sure`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub times: Times,
    pub sure: Vec<Option<f32>>,
}

/// The aligner `text`'s words go to here: DJ Sugar's own CTC aligner where its parts are on hand
/// ([`ctc_ready`]) and it can spell the words, else none (the lines stay timed by line).
pub fn route(text: &str) -> Route {
    djsugar_asr::route::route(text, ctc_ready())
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
) -> Result<Option<Placed>, String> {
    match route(&words.concat()) {
        Route::Ctc => {
            let placed = by_ctc(samples, levels, level_rate, words, going, told);
            // Kept for the next song: let go after every one (a check given way to as well), it was loaded ten times
            // in three minutes, 217 MB of NPU context each, and warmed the phone. Let go once unused for
            // [`CTC_IDLE`], or when memory runs short.
            used();
            crate::held::give_back();
            placed
        }
        Route::Neither => Ok(None),
    }
}

/// How the names of DJ Sugar's own aligner's parts begin, in the NPU lists.
pub const CTC_PARTS: &str = "ctc.";

/// Where DJ Sugar's own aligner's parts are, once on hand.
static CTC: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Runs the CTC aligner with the parts in `dir` (its letters, a part for the CPU, one for the NPU where the
/// phone has one, one for LiteRT's GPU delegate): the NPU's first, then the GPU's, then the CPU's.
/// Loaded ahead by the view that shows words (see [`crate::preload`]), not here.
pub fn set_ctc(dir: std::path::PathBuf) {
    let _ = CTC.set(dir);
}

/// Loads the CTC aligner ahead of the next song's words, on a low-priority thread, where none is kept or loading:
/// LiteRT compiles it for the NPU or GPU (seconds), which mid-song stalled the screen; a Snapdragon's NPU context
/// (MMS8, ~227 MB) loads too, after the stems and beats ahead of it (see [`crate::preload`]).
pub fn preload() {
    static LOADING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering::Relaxed;
    if CTC.get().is_none() {
        return;
    }
    let kept = CTC_LOADED.try_lock().map_or(true, |slot| slot.is_some());
    if kept || LOADING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        crate::background::lower_priority();
        crate::background::pause_while_away("aligner");
        match ctc_aligner() {
            // Loaded ahead counts as a use: unused after it, it goes after CTC_IDLE as one used would.
            Ok(_) => used(),
            Err(why) => crate::note(&format!("aligner: not loaded ahead: {why}")),
        }
        LOADING.store(false, Relaxed);
    });
}

/// Whether the CTC aligner's parts are on hand.
pub fn ctc_ready() -> bool {
    CTC.get().is_some()
}

/// The CTC aligner while a song is aligned: a few hundred megabytes.
type Kept = (std::sync::Arc<djsugar_asr::ctc::Aligner>, crate::held::Loaded);
static CTC_LOADED: std::sync::Mutex<Option<Kept>> = std::sync::Mutex::new(None);

/// How long the CTC aligner stays loaded unused: across a song and the next one's words, not for good.
const CTC_IDLE: std::time::Duration = std::time::Duration::from_secs(180);

/// When the CTC aligner was last used; None before it ever was.
static CTC_USED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Notes that the aligner was just used, and starts (once) what lets it go after [`CTC_IDLE`] unused.
fn used() {
    *CTC_USED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::time::Instant::now());
    static REAPER: std::sync::Once = std::sync::Once::new();
    REAPER.call_once(|| {
        std::thread::spawn(|| {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(15));
                let last = *CTC_USED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if idle_long(last, std::time::Instant::now()) && let_go() {
                    crate::note(&format!("aligner: let go of the CTC model after {} s unused", CTC_IDLE.as_secs()));
                    crate::held::give_back();
                }
            }
        });
    });
}

/// Whether an aligner last used at `last` has been idle long enough at `now` to be let go.
fn idle_long(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_some_and(|l| now.saturating_duration_since(l) >= CTC_IDLE)
}

/// Lets go of the CTC aligner's NPU context if no song uses it and it ran no window for `idle`: a bigger model's
/// load makes room with it as with Beat This!'s ([`crate::npu`]); its own wait is [`CTC_IDLE`].
pub(crate) fn let_go_npu(idle: std::time::Duration) -> bool {
    let mut slot = CTC_LOADED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let on_npu = slot.as_ref().is_some_and(|(al, _)| {
        std::sync::Arc::strong_count(al) == 1
            && al.chips().iter().any(|c| djsugar_infer::Kind::parse(c) == Some(djsugar_infer::Kind::Qnn))
    });
    let last = *CTC_USED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let idle_for = last.map_or(std::time::Duration::MAX, |l| l.elapsed());
    on_npu && idle_for >= idle && slot.take().is_some()
}

/// Lets go of the kept CTC aligner, made again when next asked for; a user holding it keeps it until done.
pub(crate) fn let_go() -> bool {
    CTC_LOADED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().is_some()
}

fn ctc_aligner() -> Result<std::sync::Arc<djsugar_asr::ctc::Aligner>, String> {
    let mut slot = CTC_LOADED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((al, _)) = slot.as_ref() {
        return Ok(al.clone());
    }
    let dir = CTC.get().ok_or("no CTC parts")?;
    let began = std::time::Instant::now();
    let (al, refused) = djsugar_asr::ctc::load_told(dir, &djsugar_infer::backends())?;
    let al = std::sync::Arc::new(al);
    if !refused.is_empty() {
        crate::note(&format!("aligner: passed over before the one kept: {}", refused.join("; ")));
    }
    // Which build of the NPU part it is, by the start of its hash as listed: a phone's log tells a new one apart.
    let hash = std::fs::read_to_string(dir.join(format!("{}.bin.sha256", djsugar_asr::ctc::NAME))).unwrap_or_default();
    let build = hash.get(..12).map(|h| format!(", NPU part {h}")).unwrap_or_default();
    crate::note(&format!("aligner: the CTC model loaded as {al:?}{build} in {} ms", began.elapsed().as_millis()));
    // Only the parts of the chips it runs on: every chip's parts in the folder were counted, 1145 MB for a 221 MB
    // NPU part.
    let chips = al.chips();
    let files = chips.iter().filter_map(|c| djsugar_infer::Kind::parse(c)).flat_map(|k| {
        let file = dir.join(k.file(djsugar_asr::ctc::NAME));
        let bin = (k == djsugar_infer::Kind::Qnn).then(|| file.with_extension("bin"));
        std::iter::once(file).chain(bin)
    });
    let loaded = crate::held::Loaded::new("the CTC aligner", chips.join(" and "), crate::held::file_bytes(files));
    *slot = Some((al.clone(), loaded));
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
) -> Result<Option<Placed>, String> {
    crate::background::pause_while_away("aligner");
    if !going() {
        return Ok(None);
    }
    let al = ctc_aligner()?;
    let sung = Sung::of(samples, levels, level_rate);
    told(5);
    let at = std::time::Instant::now();
    let e = match al.emissions(&sung.sound, djsugar_asr::ctc::level(samples), going) {
        Err(_) if !going() => return Ok(None),
        e => e?,
    };
    crate::note(&format!(
        "aligner: {} s of singing scored by the CTC model in {} ms",
        sung.sound.len() / RATE as usize,
        at.elapsed().as_millis()
    ));
    if !going() {
        return Ok(None);
    }
    let share = djsugar_asr::ctc::heard_share(&e, &al.vocab, words);
    crate::note(&format!("aligner: {:.0}% of the lyrics' letters heard sung", share * 100.0));
    SHARE.store(share.to_bits(), std::sync::atomic::Ordering::Relaxed);
    // The same letters with each word turned round: what chance alone matches in this recording. A quiet voice
    // under loud music is heard in few letters, so its share is low for the right words too; well above chance
    // it is still this song's.
    let turned: Vec<String> = words.iter().map(|w| w.chars().rev().collect()).collect();
    let chance = djsugar_asr::ctc::heard_share(&e, &al.vocab, &turned);
    CHANCE.store(chance.to_bits(), std::sync::atomic::Ordering::Relaxed);
    if share < HEARD && !above_chance(share, chance) {
        crate::note(&format!("aligner: chance alone matches {:.0}% of these letters", chance * 100.0));
        return Err(crate::word_timing::UNHEARD.into());
    }
    if share < HEARD {
        crate::note(&format!(
            "aligner: few letters heard, but {:.1}x what chance matches ({:.0}%): a quiet voice, this song's",
            share / chance.max(1e-6),
            chance * 100.0
        ));
    }
    // Laid in one path over the whole sung sound: in pieces each was given more words than it held, and a CTC path
    // must lay every letter it is given, so the words were squeezed into a piece and drifted further with each.
    let laid = djsugar_asr::ctc::place_sure(&e, &al.vocab, words)?;
    let sure = laid.iter().map(|w| w.map(|w| w.2)).collect();
    let times = al.early(laid.into_iter().map(|w| w.map(|(s, e, _)| (s, e))).collect());
    let times = times.into_iter().map(|t| t.map(|(s, e)| (sung.track(s), sung.track(e)))).collect();
    Ok(Some(Placed { times, sure }))
}

/// Least share of the lyrics' triples heard sung ([`djsugar_asr::ctc::heard_share`], sound-folded, partial lyrics
/// by their own share) to be this song's; below it they are another song's. Rap over heavy production is heard at
/// a third of its letters, another song at a sixth; a site's single line still falls short.
const HEARD: f64 = 0.15;

/// The share of letters heard sung in the last lyrics the aligner was given, as bits of an f64.
static SHARE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The share of the last lyrics' letters heard sung, 0 to 1.
pub fn last_share() -> f64 {
    f64::from_bits(SHARE.load(std::sync::atomic::Ordering::Relaxed))
}

/// The share chance matched in the last recording: the same lyrics with each word turned round.
static CHANCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// What chance alone matched of the last lyrics' letters ([`last_share`]'s baseline), 0 to 1.
pub fn last_chance() -> f64 {
    f64::from_bits(CHANCE.load(std::sync::atomic::Ordering::Relaxed))
}

/// Least share for a quiet voice taken as this song's, and how many times chance's it must be.
const QUIET_LEAST: f64 = 0.08;
const OVER_CHANCE: f64 = 3.0;

/// Whether a share of letters heard is this song's by being far above what chance matches in the same recording,
/// for a voice too quiet to reach `HEARD`.
pub fn above_chance(share: f64, chance: f64) -> bool {
    share >= QUIET_LEAST && share >= OVER_CHANCE * chance
}

/// The sample rate the models listen at.
const RATE: f64 = djsugar_asr::ctc::RATE;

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
    #[test]
    fn a_quiet_voice_well_above_chance_is_this_songs() {
        use super::above_chance;
        assert!(above_chance(0.12, 0.03), "a quiet rap heard at 12%, chance at 3%");
        assert!(!above_chance(0.12, 0.06), "only twice chance: as likely another song's");
        assert!(!above_chance(0.05, 0.0), "too few letters to tell");
    }

    #[test]
    fn the_last_chance_share_reads_back_as_recorded() {
        super::CHANCE.store(0.04f64.to_bits(), std::sync::atomic::Ordering::Relaxed);
        assert_eq!(super::last_chance(), 0.04);
    }

    use super::*;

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

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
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
        let got = djsugar_asr::ctc::place(&e, &vocab, &words).unwrap();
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

    #[test]
    fn the_ctc_aligner_stays_loaded_between_songs_and_goes_once_idle() {
        let now = std::time::Instant::now();
        assert!(!super::idle_long(None, now));
        assert!(!super::idle_long(Some(now), now + std::time::Duration::from_secs(30)));
        assert!(super::idle_long(Some(now), now + super::CTC_IDLE));
    }
}
