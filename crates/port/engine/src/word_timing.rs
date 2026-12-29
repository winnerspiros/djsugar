//! Times each word of a track's lyrics by listening: DJ Sugar's own CTC aligner places the words through the track
//! ([`time_words`]) and checks timed lyrics against the singing ([`check_words`]). Until its model is on hand
//! ([`crate::aligner::ctc_ready`]) lyrics stay timed by line.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use crate::lyrics::{Line, Word};

/// What [`time_words`] is doing, for the DJ to see.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Listening, 0 to 100 percent.
    Listening(i32),
}

/// Set to call off the listening under way.
static STOP: AtomicBool = AtomicBool::new(false);

/// Calls off the listening under way, which ends at its next step with nothing kept.
pub fn stop() {
    STOP.store(true, Relaxed);
}

fn going() -> bool {
    if STOP.load(Relaxed) {
        return false;
    }
    let Some(to) = CHECKING.load(Relaxed).then(giving_way).flatten() else { return true };
    *GAVE_WAY.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(to);
    false
}

/// What the check under way gave way to, once it has.
static GAVE_WAY: std::sync::Mutex<Option<&'static str>> = std::sync::Mutex::new(None);

/// Set while timed lyrics are held against the singing ([`check_words`]): the aligner then works for words that
/// are shown already, so it gives way to anything else that wants them.
static CHECKING: AtomicBool = AtomicBool::new(false);

/// How many songs' untimed lyrics wait to be timed ([`wanted`]).
static WANTED: AtomicUsize = AtomicUsize::new(0);

/// Untimed lyrics waiting to be timed while it is held: a check under way gives way to them.
pub struct Wanted(());

impl Drop for Wanted {
    fn drop(&mut self) {
        WANTED.fetch_sub(1, Relaxed);
    }
}

/// Notes that a song's untimed lyrics wait to be timed, until the [`Wanted`] is dropped.
pub fn wanted() -> Wanted {
    WANTED.fetch_add(1, Relaxed);
    Wanted(())
}

/// What a check under way gives way to: untimed lyrics waiting, or a song's beats, stems or words waiting for the
/// turn.
fn giving_way() -> Option<&'static str> {
    if WANTED.load(Relaxed) > 0 {
        return Some("untimed lyrics");
    }
    if crate::background::yield_to_mix() {
        return Some("a mix coming up hot");
    }
    match crate::background::waiting_before(crate::background::Work::Words)? {
        crate::background::Work::Beats => Some("a song's beats"),
        crate::background::Work::Stems => Some("a deck's stems"),
        _ => Some("another song's words"),
    }
}

/// Where [`time_words`] reports its [`Stage`].
pub type Report = std::sync::Arc<dyn Fn(Stage) + Send + Sync>;

/// Times each word of `lines` from the track at `path` (its vocal stem if any) with DJ Sugar's own CTC aligner.
/// Err while its model is not on hand: the lines stay timed by line until it is.
pub fn time_words(path: &Path, lines: &[Line], report: Report) -> Result<Vec<Line>, String> {
    if !crate::aligner::ctc_ready() {
        return Err("the aligner's model is not on hand yet".into());
    }
    by_aligner(path, lines, &report)?.ok_or_else(|| "the aligner can't place these words".into())
}

/// Words of `lines` placed in a short separated vocal region (`vocal` frames at `rate`, starting `at` seconds into
/// the song), at background priority, with the region's level every [`crate::vocals::RATE`]th of a second (0 to
/// 255). Times are the song's. None where the aligner can't be used or place them.
pub fn time_region(vocal: &[[f32; 2]], rate: u32, at: f64, lines: &[Line]) -> Result<Option<Vec<Line>>, String> {
    if !crate::aligner::ctc_ready() {
        return Err("the aligner's model is not on hand yet".into());
    }
    let written = spoken(lines);
    let words: Vec<String> = written.iter().map(|w| w.1.clone()).collect();
    if words.is_empty() || crate::aligner::route(&words.concat()) == crate::aligner::Route::Neither {
        return Ok(None);
    }
    crate::background::lower_priority();
    let Some(_turn) = crate::background::turn_while(crate::background::Work::Words, going) else {
        return Err("stopped".into());
    };
    let mono: Vec<f32> = vocal.iter().map(|f| (f[0] + f[1]) * 0.5).collect();
    let samples = djsugar_separation::resample(&mono, rate, djsugar_asr::ctc::RATE as u32)?;
    let levels = region_levels(vocal, rate);
    let local = retimed(lines, 1.0, -at);
    let quiet = |_| {};
    let Some(placed) = crate::aligner::times(&samples, Some(&levels), crate::vocals::RATE, &words, &going, &quiet)?
    else {
        return Ok(None);
    };
    Ok(Some(retimed(&lay(&local, &written, placed), 1.0, at)))
}

/// A region's level every [`crate::vocals::RATE`]th of a second, 0 to 255 against its loudest.
pub fn region_levels(frames: &[[f32; 2]], rate: u32) -> Vec<u8> {
    let hop = (f64::from(rate) / crate::vocals::RATE).round().max(1.0) as usize;
    let rms: Vec<f32> = frames
        .chunks(hop)
        .map(|c| (c.iter().map(|f| (f[0] * f[0] + f[1] * f[1]) * 0.5).sum::<f32>() / c.len() as f32).sqrt())
        .collect();
    let top = rms.iter().copied().fold(1e-9, f32::max);
    rms.iter().map(|r| (r / top * 255.0).round() as u8).collect()
}

/// `lines` timed by the forced aligner; None where it can't be used.
fn by_aligner(path: &Path, lines: &[Line], report: &Report) -> Result<Option<Vec<Line>>, String> {
    let written = spoken(lines);
    let words: Vec<String> = written.iter().map(|w| w.1.clone()).collect();
    let route = crate::aligner::route(&words.concat());
    if words.is_empty() || route == crate::aligner::Route::Neither {
        return Ok(None);
    }
    STOP.store(false, Relaxed);
    // The aligner is heavy work: it waits its turn behind the song's beats.
    let Some(_turn) = crate::background::turn_while(crate::background::Work::Words, going) else {
        return Err("stopped".into());
    };
    let began = std::time::Instant::now();
    let samples = vocals(path)?;
    let read = began.elapsed();
    report(Stage::Listening(0));
    let levels = crate::vocals::cached(path);
    let told = |p| report(Stage::Listening(p));
    let Some(placed) = crate::aligner::times(&samples, levels.as_deref(), crate::vocals::RATE, &words, &going, &told)?
    else {
        return Ok(None);
    };
    crate::note(&format!(
        "aligner: {} words, sound read in {} ms, placed in {} ms",
        words.len(),
        read.as_millis(),
        (began.elapsed() - read).as_millis()
    ));
    report(Stage::Listening(100));
    Ok(Some(lay(lines, &written, placed)))
}

/// The tag of lyrics whose times this app has held against the track, so that it doesn't again.
/// Raised when the check grows stricter, so files passed by an older one are heard again.
pub const CHECKED: &str = "[re:DJ Sugar checked 3]";

/// How finely the aligner places a word: places that disagree by less on the whole say nothing.
const HEARD_FINELY: f64 = 0.12;
/// How many lines a check takes at least, three times over: fewer can't tell.
const SAMPLE: usize = 5;
/// What holding timed lyrics against a track found.
#[derive(Clone, Debug, PartialEq)]
pub enum Checked {
    /// The words are sung where they say.
    Right,
    /// The lines are sung where they say, and each word in them is here set where it is heard.
    Placed(Vec<Line>),
    /// They were off, and are here set where they are heard.
    Mended(Vec<Line>),
}

/// How far, in seconds, lyrics may be taken to sit from the track's vocals.
const REACH: f64 = 45.0;

/// `lines` with every time moved to `time * speed + offset`.
pub fn retimed(lines: &[Line], speed: f64, offset: f64) -> Vec<Line> {
    let on = |t: f64| (t * speed + offset).max(0.0);
    lines
        .iter()
        .map(|l| Line {
            start: l.start.map(on),
            end: l.end.map(on),
            words: l.words.iter().map(|w| Word { start: on(w.start), text: w.text.clone() }).collect(),
            text: l.text.clone(),
        })
        .collect()
}

/// What the aligner says of lyrics it does not hear sung, or hears sung elsewhere than their lines say.
pub const ELSEWHERE: &str = "the aligner hears other words, or these elsewhere: another song's";

/// What the aligner says of lyrics it hears too few letters of sung at all: another song's, whoever gave them.
pub const UNHEARD: &str = "the aligner hears too few of these letters sung: another song's";

/// Whether the aligner's `why` takes the lyrics for another song's.
pub fn others(why: &str) -> bool {
    why == ELSEWHERE || why == UNHEARD
}

/// What [`check_words`] says when the aligner can't place the lines.
pub const CANT_TELL: &str = "the aligner can't tell where these lines are sung";

/// Holds timed lyrics against the track at `path` (they can drift, or be off by what a video adds) with DJ Sugar's
/// own aligner, setting words where they are heard. Err where it can't tell or its model is not on hand yet.
pub fn check_words(path: &Path, lines: &[Line], report: Report) -> Result<Checked, String> {
    if !crate::aligner::ctc_ready() {
        return Err("the aligner's model is not on hand yet".into());
    }
    let began = std::time::Instant::now();
    STOP.store(false, Relaxed);
    let checked = by_aligner_check(path, lines, &report);
    CHECKING.store(false, Relaxed);
    // Given way, what was heard is not taken for a check: the lyrics are checked again when the track next loads.
    match GAVE_WAY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
        Some(to) => Err(format!("the check gave way to {to} after {:.0} s", began.elapsed().as_secs_f64())),
        None => checked?.ok_or_else(|| CANT_TELL.into()),
    }
}

/// [`check_words`] by the CTC aligner: where it hears each line start is held against the lyrics ([`agreed`]).
/// None where it can't be used or can't tell: it lays any words somewhere, so another song's are told by not
/// landing where their lines say.
fn by_aligner_check(path: &Path, lines: &[Line], report: &Report) -> Result<Option<Checked>, String> {
    let written = spoken(lines);
    let words: Vec<String> = written.iter().map(|w| w.1.clone()).collect();
    if words.is_empty() || crate::aligner::route(&words.concat()) == crate::aligner::Route::Neither {
        return Ok(None);
    }
    let Some(_turn) = crate::background::turn_while(crate::background::Work::Words, going) else {
        return Err("stopped".into());
    };
    *GAVE_WAY.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    CHECKING.store(true, Relaxed);
    let began = std::time::Instant::now();
    report(Stage::Listening(0));
    let samples = vocals(path)?;
    let levels = crate::vocals::cached(path);
    let told = |p| report(Stage::Listening(p));
    let Some(placed) = crate::aligner::times(&samples, levels.as_deref(), crate::vocals::RATE, &words, &going, &told)?
    else {
        return Ok(None);
    };
    let checked = agreed(lines, &lay(lines, &written, placed));
    let enough = lines.iter().filter(|l| l.start.is_some()).count() >= SAMPLE * 3;
    let said = match &checked {
        Some(Checked::Right) => "right",
        Some(Checked::Placed(_)) => "right, words placed",
        Some(Checked::Mended(_)) => "moved as a whole",
        _ => "not where its lines say",
    };
    crate::note(&format!("lyrics check: the aligner heard them {said} in {} ms", began.elapsed().as_millis()));
    report(Stage::Listening(100));
    if checked.is_none() && enough {
        return Err(ELSEWHERE.into());
    }
    Ok(checked)
}

/// How far, in seconds, the aligner may hear a line start from where the lyrics start it, all moved alike, and
/// the two agree; and the share of lines that must.
const AGREE: f64 = 0.5;
const AGREEING: f64 = 0.8;

/// What the aligner's `heard` lines (the same lines, each word where it laid it) say of `lines` as timed: right
/// when most lines start where it heard them, moved as a whole when they do once all are moved alike, else None.
fn agreed(lines: &[Line], heard: &[Line]) -> Option<Checked> {
    let pairs: Vec<(f64, f64)> =
        lines.iter().zip(heard).filter_map(|(l, h)| Some((l.start?, h.words.first()?.start))).collect();
    if pairs.len() < SAMPLE * 3 {
        return None;
    }
    let mut by: Vec<f64> = pairs.iter().map(|(said, at)| at - said).collect();
    by.sort_by(f64::total_cmp);
    let shift = (by[by.len() / 2] + by[(by.len() - 1) / 2]) / 2.0;
    let agree = by.iter().filter(|d| (*d - shift).abs() <= AGREE).count();
    if (agree as f64) < AGREEING * pairs.len() as f64 || shift.abs() > REACH {
        return None;
    }
    let worded = lines.iter().any(|l| !l.words.is_empty());
    if shift.abs() < HEARD_FINELY {
        return Some(if worded { Checked::Right } else { Checked::Placed(placed(lines, heard)) });
    }
    let set = retimed(lines, 1.0, shift);
    Some(Checked::Mended(if worded { set } else { placed(&set, heard) }))
}

/// `lines`, timed by line only, with each word where the aligner `heard` it.
fn placed(lines: &[Line], heard: &[Line]) -> Vec<Line> {
    let mut out = lines.to_vec();
    for (i, h) in heard.iter().enumerate() {
        let (Some(start), Some(first)) = (lines[i].start, h.words.first()) else { continue };
        let until = lines[i + 1..].iter().find_map(|l| l.start).unwrap_or(f64::INFINITY);
        if (first.start - start).abs() > OWN_LINE || h.words.last().is_some_and(|w| w.start >= until) {
            continue;
        }
        let mut at = if (first.start - start).abs() < HEARD_FINELY { start } else { first.start };
        out[i].start = Some(at);
        out[i].words = h
            .words
            .iter()
            .enumerate()
            .map(|(w, word)| {
                if w > 0 {
                    at = word.start.max(at + 0.04);
                }
                Word { start: at, text: word.text.clone() }
            })
            .collect();
    }
    out
}

/// How far from where its line says it starts a line's first word may be heard and the hearing be believed.
const OWN_LINE: f64 = 0.6;

/// The last track a deck loaded, as it decoded it: listening to it then reads no file.
static GIVEN: std::sync::Mutex<Option<(std::path::PathBuf, std::sync::Arc<crate::Audio>)>> =
    std::sync::Mutex::new(None);

/// Hands over the track at `path` as a deck has decoded it, for the listening that may follow.
pub fn give(path: &Path, audio: std::sync::Arc<crate::Audio>) {
    *GIVEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((path.to_owned(), audio));
}

/// The last sound [`vocals`] made, by the file it read: the aligner and a check after it each read and resampled
/// the same track again.
static HEARD_SOUND: std::sync::Mutex<Option<(std::path::PathBuf, std::sync::Arc<Vec<f32>>)>> =
    std::sync::Mutex::new(None);

/// Lets go of the last track handed over and the last vocals heard, read from their files again if wanted.
pub(crate) fn let_go() -> bool {
    let given = GIVEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().is_some();
    HEARD_SOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().is_some() || given
}

/// The track's vocals, mono, at the rate the model listens at.
pub(crate) fn vocals(path: &Path) -> Result<std::sync::Arc<Vec<f32>>, String> {
    use crate::stems::StemSource;
    let path = &crate::cache::replaced(path);
    let stem = match crate::stems::find(path) {
        Some(StemSource::Files(files)) if files.len() == 4 => Some(files[3].clone()),
        _ => None,
    };
    let source = stem.clone().unwrap_or_else(|| path.to_owned());
    let kept = HEARD_SOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    if let Some((_, sound)) = kept.filter(|(p, _)| *p == source) {
        return Ok(sound);
    }
    let given = match stem {
        Some(_) => None,
        None => GIVEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().filter(|(p, _)| p == path),
    };
    let audio = match given {
        Some((_, audio)) => audio,
        None => std::sync::Arc::new(crate::decode::decode(stem.as_deref().unwrap_or(path))?),
    };
    let heard: Vec<f32> = audio.decoded_chunks().flatten().map(|f| (f[0] + f[1]) * 0.5).collect();
    let rate = djsugar_asr::ctc::RATE as u32;
    let sound = std::sync::Arc::new(djsugar_separation::resample(&heard, audio.sample_rate, rate)?);
    *HEARD_SOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((source, sound.clone()));
    Ok(sound)
}

/// Every written word of `lines`: its line, its text with the space after, and its plain form.
fn written(lines: &[Line]) -> Vec<(usize, String, String)> {
    let mut written = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut words = words_of(&line.text);
        if let Some(last) = words.last_mut() {
            last.push(' ');
        }
        for w in words {
            let p = plain(&w);
            written.push((i, w, p));
        }
    }
    written
}

fn plain(word: &str) -> String {
    word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The words of a line as written, each with the spaces after it, so
/// joined they make the line again.
fn words_of(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut spaces = false;
    for c in text.trim().chars() {
        if c.is_whitespace() {
            spaces = true;
        } else if spaces {
            out.push(std::mem::take(&mut word));
            spaces = false;
        }
        word.push(c);
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// [`written`], without the space after each line's last word.
fn spoken(lines: &[Line]) -> Vec<(usize, String, String)> {
    let mut written = written(lines);
    for i in 0..written.len() {
        if written.get(i + 1).is_none_or(|next| next.0 != written[i].0) {
            written[i].1.pop();
        }
    }
    written
}

/// How sure, on average over its words, the aligner must be of a line ([`crate::aligner::Placed::sure`]) for it to
/// be timed: a forced path lays every word somewhere, so lyrics heard at 42% had every line timed, the unheard
/// ones where nothing of them is sung. A line it is less sure of stays plain, shown untimed.
const LINE_SURE: f32 = 0.5;

/// `lines` with their [`spoken`] words timed: each by its `(start, end)` where it has one, the rest spread
/// between the timed words around them by length; a line the aligner is not sure of ([`LINE_SURE`]) left untimed.
fn lay(lines: &[Line], written: &[(usize, String, String)], placed: crate::aligner::Placed) -> Vec<Line> {
    let crate::aligner::Placed { mut times, sure } = placed;
    let length = |k: usize| written[k].1.chars().count().max(1) as f64;
    let mut k = 0;
    while k < times.len() {
        if times[k].is_some() {
            k += 1;
            continue;
        }
        let first = k;
        while k < times.len() && times[k].is_none() {
            k += 1;
        }
        // Words first..k have no time: fit them between their neighbors.
        let from = first.checked_sub(1).and_then(|p| times[p]).map(|t| t.1).or_else(|| lines[written[first].0].start);
        let to = times.get(k).copied().flatten().map(|t| t.0);
        let total: f64 = (first..k).map(length).sum();
        let (from, to) = match (from, to) {
            (Some(a), Some(b)) if b > a => (a, b),
            (Some(a), _) => (a, a + total * 0.08 + 0.35 * (k - first) as f64),
            (None, Some(b)) => ((b - total * 0.08 - 0.35 * (k - first) as f64).max(0.0), b),
            (None, None) => (0.0, 0.0),
        };
        let mut at = from;
        for (w, time) in times.iter_mut().enumerate().take(k).skip(first) {
            let span = (to - from) * length(w) / total;
            *time = Some((at, at + span));
            at += span;
        }
    }
    // Keep the times in order, as the lyrics are sung.
    let mut last = 0.0f64;
    for t in times.iter_mut().flatten() {
        t.0 = t.0.max(last);
        t.1 = t.1.max(t.0);
        last = t.0;
    }
    let mut out: Vec<Line> = Vec::with_capacity(lines.len());
    let mut w = 0;
    let mut previous_end = 0.0;
    for (i, line) in lines.iter().enumerate() {
        let mut words = Vec::new();
        let mut end = None;
        let first_word = w;
        while w < written.len() && written[w].0 == i {
            let (start, stop) = times[w].unwrap_or((previous_end, previous_end));
            words.push(Word { start, text: written[w].1.clone() });
            end = Some(stop);
            w += 1;
        }
        let start = match words.first() {
            Some(first) => Some(first.start),
            // A break between verses: from the end of the line before.
            None => Some(line.start.unwrap_or(previous_end).max(previous_end)),
        };
        if let Some(e) = end {
            previous_end = e;
        }
        let heard: Vec<f32> = (first_word..w).filter_map(|k| sure.get(k).copied().flatten()).collect();
        let doubted = !heard.is_empty() && heard.iter().sum::<f32>() / (heard.len() as f32) < LINE_SURE;
        if doubted {
            out.push(Line { start: None, text: line.text.trim().to_owned(), words: Vec::new(), end: None });
            continue;
        }
        out.push(Line { start, text: line.text.trim().to_owned(), words, end });
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn region_levels_rise_with_the_singing() {
        let rate = 44_100;
        let frames: Vec<[f32; 2]> = (0..rate).map(|i| if i < rate / 2 { [0.01; 2] } else { [0.5; 2] }).collect();
        let l = super::region_levels(&frames, rate as u32);
        assert!(l.first() < l.last() && *l.last().unwrap() == 255);
    }

    use super::*;

    #[test]
    fn a_track_let_go_for_its_opus_is_read_from_the_opus() {
        let dir = std::env::temp_dir().join(format!("djs-replaced-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (aac, opus) = (dir.join("v.m4a"), dir.join("v.webm"));
        std::fs::write(&opus, b"x").unwrap();
        assert_eq!(crate::cache::replaced(&aac), opus);
        assert_eq!(crate::cache::replaced(&opus), opus);
        assert_eq!(crate::cache::replaced(&dir.join("gone.m4a")), dir.join("gone.m4a"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_check_gives_way_to_untimed_lyrics_and_to_work_waiting_for_its_turn() {
        use crate::background::{Work, turn_while};
        let _turn = turn_while(Work::Words, || true).unwrap();
        let gave_way = || GAVE_WAY.lock().unwrap().take();
        CHECKING.store(true, Relaxed);
        assert!(going(), "nothing waits");
        let untimed = wanted();
        assert!(!going());
        assert_eq!(gave_way(), Some("untimed lyrics"));
        drop(untimed);
        assert!(going());
        let left = std::sync::Arc::new(AtomicBool::new(false));
        let leaves = left.clone();
        let other = std::thread::spawn(move || turn_while(Work::Words, || !leaves.load(Relaxed)).is_none());
        let waited =
            (0..500).take_while(|_| going()).map(|_| std::thread::sleep(std::time::Duration::from_millis(10))).count();
        assert!(waited < 500, "the check went on while another song waited for its turn");
        assert_eq!(gave_way(), Some("another song's words"));
        left.store(true, Relaxed);
        assert!(other.join().unwrap());
        CHECKING.store(false, Relaxed);
    }
    /// A song whose word `k` of `words` is sung at `at(k)`, as the CTC aligner's frames (letters a to j), and
    /// `lines` (one word each, timed by `said`) laid on it by the aligner, as [`by_aligner_check`] lays them.
    fn heard_by_ctc(words: &[&str], at: impl Fn(usize) -> f64, lines: &[Line]) -> Vec<Line> {
        let letters = ["<blank>", "a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
        let vocab = djsugar_asr::ctc::Vocab::new(&letters);
        let step = 0.02;
        let frames = ((at(words.len() - 1) + 10.0) / step) as usize;
        let mut rows = vec![-20.0f32; frames * letters.len()];
        for t in 0..frames {
            rows[t * letters.len()] = 0.0;
        }
        for (k, w) in words.iter().enumerate() {
            let f = (at(k) / step) as usize;
            for (i, c) in w.chars().enumerate() {
                let class = letters.iter().position(|l| l.starts_with(c)).unwrap();
                rows[(f + i * 3) * letters.len()] = -20.0;
                rows[(f + i * 3) * letters.len() + class] = 0.0;
            }
        }
        let e = djsugar_asr::ctc::Emissions { classes: letters.len(), rows, step };
        let written = spoken(lines);
        let plain: Vec<String> = written.iter().map(|w| w.1.clone()).collect();
        let laid = djsugar_asr::ctc::place_sure(&e, &vocab, &plain).unwrap();
        let sure = laid.iter().map(|w| w.map(|w| w.2)).collect();
        let times = laid.into_iter().map(|w| w.map(|(s, e, _)| (s, e))).collect();
        lay(lines, &written, crate::aligner::Placed { times, sure })
    }

    /// Words laid at `times`, the aligner's sureness of them not told.
    fn laid(times: crate::aligner::Times) -> crate::aligner::Placed {
        let sure = vec![None; times.len()];
        crate::aligner::Placed { times, sure }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_aligner_passes_lyrics_sung_where_they_say_and_never_another_songs() {
        let song = ["bad", "cab", "dace", "bead", "ace", "dab"];
        let words: Vec<&str> = (0..30).map(|k| song[k % song.len()]).collect();
        let at = |k: usize| 5.0 + k as f64 * 4.0 + f64::from((k * k * 7 % 11) as u32) * 0.3;
        let timed = |text: &[&str], when: &dyn Fn(usize) -> f64| -> Vec<Line> {
            (0..text.len()).map(|k| Line { start: Some(when(k)), text: text[k].into(), ..Line::default() }).collect()
        };
        // Its own lines, as timed: right, each word placed where it is sung.
        let own = timed(&words, &at);
        match agreed(&own, &heard_by_ctc(&words, at, &own)) {
            Some(Checked::Placed(set)) => assert!(set.iter().zip(&own).all(|(s, o)| s.start == o.start)),
            other => panic!("{other:?}"),
        }
        // Its own lines 1.4 s early everywhere: moved as a whole.
        let early = timed(&words, &|k| at(k) - 1.4);
        match agreed(&early, &heard_by_ctc(&words, at, &early)) {
            Some(Checked::Mended(set)) => {
                assert!(set.iter().zip(&own).all(|(s, o)| (s.start.unwrap() - o.start.unwrap()).abs() < 0.1))
            }
            other => panic!("{other:?}"),
        }
        // Another song's lines, timed for it: never passed.
        let other: Vec<&str> = (0..30).map(|k| ["fig", "hij", "jig", "fiji"][k % 4]).collect();
        let theirs = timed(&other, &|k| 3.0 + k as f64 * 3.7 + f64::from((k * 5 % 7) as u32) * 0.5);
        assert_eq!(agreed(&theirs, &heard_by_ctc(&words, at, &theirs)), None);
        // This song's words but timed for another: not passed either.
        let elsewhere = timed(&words, &|k| 3.0 + k as f64 * 3.7 + f64::from((k * 5 % 7) as u32) * 0.5);
        assert_eq!(agreed(&elsewhere, &heard_by_ctc(&words, at, &elsewhere)), None);
    }

    fn line(text: &str) -> Line {
        Line { text: text.into(), ..Line::default() }
    }

    #[test]
    fn splits_a_line_into_words_with_their_spaces() {
        assert_eq!(words_of("Hold the  line"), vec!["Hold ", "the  ", "line"]);
        assert_eq!(words_of(""), Vec::<String>::new());
    }

    #[test]
    fn lays_placed_words_that_read_back_word_timed() {
        let lines = vec![line("Hold the line")];
        let out = lay(&lines, &spoken(&lines), laid(vec![Some((1.0, 1.5)), Some((1.5, 2.0)), Some((2.0, 3.5))]));
        let back = crate::lyrics::parse(&crate::lyrics::to_lrc(&out)).unwrap();
        assert_eq!(back[0].words.len(), 3);
        assert_eq!(back[0].words[1].start, 1.5);
        assert_eq!(back[0].end, Some(3.5));
    }

    #[test]
    fn words_not_placed_come_after_those_that_were() {
        let lines = vec![line("Hold the line"), line("and wait")];
        let out = lay(&lines, &spoken(&lines), laid(vec![Some((1.0, 1.5)), Some((1.5, 3.0)), None, None, None]));
        let starts: Vec<f64> = out.iter().flat_map(|l| l.words.iter().map(|w| w.start)).collect();
        assert_eq!(starts.len(), 5);
        assert!(starts.windows(2).all(|w| w[0] <= w[1]), "{starts:?}");
        assert!(starts[2] >= 1.5);
    }

    #[test]
    fn a_line_the_aligner_is_not_sure_of_stays_untimed_and_the_rest_stay_timed() {
        let lines = vec![line("Hold the line"), line("and wait"), line("for me")];
        let times = vec![
            Some((1.0, 1.5)),
            Some((1.5, 2.0)),
            Some((2.0, 3.0)),
            Some((3.0, 3.5)),
            Some((3.5, 4.0)),
            Some((4.0, 4.5)),
            Some((4.5, 5.0)),
        ];
        let sure = vec![Some(0.9), Some(0.95), Some(1.0), Some(0.1), Some(0.2), Some(0.8), None];
        let out = lay(&lines, &spoken(&lines), crate::aligner::Placed { times, sure });
        assert_eq!((out[0].start, out[0].words.len()), (Some(1.0), 3));
        assert_eq!((out[1].start, out[1].end, out[1].words.len()), (None, None, 0));
        assert_eq!(out[1].text, "and wait");
        assert_eq!(out[2].start, Some(4.0));
        // Shown plain between timed lines: the line sung is the last timed one started.
        assert_eq!(crate::lyrics::line_at(&out, 3.7), Some(0));
        assert_eq!(crate::lyrics::line_at(&out, 4.2), Some(2));
    }
}
