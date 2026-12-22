//! Times each word of a track's lyrics by listening: Whisper follows the words through the track ([`time_words`]) and
//! checks timed lyrics against the singing ([`check_words`]), mending or refusing them. Whisper base (MIT), downloaded.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use crate::lyrics::{Line, Word};
use crate::whisper::Ear;

/// Whisper base from `onnx-community/whisper-base_timestamped`, packed by [`crate::packed`]: the encoder with int8
/// MatMul weights (`quantize_dynamic`, signed; a third faster, as precise), and the decoder that reads tokens whole.
pub const MODELS: [(&str, &str); 4] = [
    ("whisper-base-encoder-int8.onnx", "dc0b87cb868222d489e104fdf77ac074d939be03c22387bcb7594d4bdf3da201"),
    ("whisper-base-decoder-plain.onnx", "56c12ab7c2b7e4143a519680248db709f33386e7169d1ff0572041a84eba3060"),
    ("whisper-base-tokens.json", "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566"),
    // The encoder again, for 20 s windows (positions cut to 1000): words lost in 30 s ones are followed again in it.
    ("whisper-base-encoder20-int8.onnx", "4cc5f1a6bddd0da5bcbbd69ab3d5fc6b01c1de2e321a66234f1acf3f9d3ed694"),
];

/// What [`time_words`] is doing, for the DJ to see.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Downloading the model, the first time.
    Downloading,
    /// Listening, 0 to 100 percent.
    Listening(i32),
    /// The lines timed so far, the rest as they were: shown while the rest are listened for.
    Timed(Vec<Line>),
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

/// Set while timed lyrics are held against the singing ([`check_words`]): Whisper then takes minutes of the
/// cores for words that are shown already, so it gives way to anything else that wants them.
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
    match crate::background::waiting_before(crate::background::Work::Words)? {
        crate::background::Work::Beats => Some("a song's beats"),
        crate::background::Work::Stems => Some("a deck's stems"),
        _ => Some("another song's words"),
    }
}

/// Where [`time_words`] reports its [`Stage`].
pub type Report = std::sync::Arc<dyn Fn(Stage) + Send + Sync>;

/// Times each word of `lines` from the track at `path` (its vocal stem if any): DJ Sugar's own CTC aligner where
/// [`crate::aligner::route`] picks it, else Whisper ([`Ear::follow`]), lines shown as timed ([`Stage::Timed`]).
pub fn time_words(path: &Path, lines: &[Line], report: Report) -> Result<Vec<Line>, String> {
    if crate::aligner::ctc_ready() {
        match by_aligner(path, lines, &report) {
            Ok(Some(timed)) => return Ok(timed),
            Ok(None) => {}
            Err(e) => crate::note(&format!("word times: the aligner failed ({e}); following with Whisper")),
        }
        if !going() {
            return Err("stopped".into());
        }
    }
    let written = spoken(lines);
    let words: Vec<&str> = written.iter().map(|w| w.1.as_str()).collect();
    if words.is_empty() {
        return Err("no words to time".into());
    }
    let told = report.clone();
    listen(path, report, |ear, samples| {
        let began = std::time::Instant::now();
        let shown = std::cell::Cell::new(0usize);
        let times = ear.follow(samples, &words, 0.0, &|so_far| {
            told(Stage::Listening((so_far.len() * 100 / words.len()) as i32));
            if so_far.len() > shown.get() {
                shown.set(so_far.len());
                if shown.get() < words.len() {
                    told(Stage::Timed(lay(lines, &written, partial(so_far, words.len()))));
                }
            }
            going()
        })?;
        crate::note(&format!(
            "whisper: {} words followed through {} s of track in {} ms",
            words.len(),
            samples.len() / crate::whisper::RATE,
            began.elapsed().as_millis()
        ));
        Ok(gathered(lay(lines, &written, partial(&times, words.len()))))
    })
}

/// Each word's (start, end) from the starts found for the first of `all` words: a word ends where the next starts,
/// at most [`WORD_LONGEST`] on; words not yet reached have none, and are spread after the last found.
fn partial(starts: &[f64], all: usize) -> Vec<Option<(f64, f64)>> {
    (0..all)
        .map(|i| {
            let start = *starts.get(i)?;
            let end = starts.get(i + 1).map_or(start + WORD_LONGEST, |&n| n.min(start + WORD_LONGEST));
            Some((start, end.max(start)))
        })
        .collect()
}

/// `lines` with each word found far before the next of its line brought up to it: a line is sung in one go, and a
/// word on its own well ahead of the rest is one the model placed in the quiet before it.
fn gathered(mut lines: Vec<Line>) -> Vec<Line> {
    for line in &mut lines {
        for i in (0..line.words.len().saturating_sub(1)).rev() {
            let next = line.words[i + 1].start;
            if next - line.words[i].start > APART {
                line.words[i].start = (next - WORD_LONGEST / 3.0).max(0.0);
            }
        }
        line.start = line.words.first().map(|w| w.start).or(line.start);
    }
    lines
}

/// Two words of one line further apart than this, seconds, are not sung as one line.
const APART: f64 = 3.0;

/// The longest a sung word is taken to last, seconds: past it, the next word is after a pause.
const WORD_LONGEST: f64 = 1.5;

/// `lines` timed by the forced aligner; None where it can't be used.
fn by_aligner(path: &Path, lines: &[Line], report: &Report) -> Result<Option<Vec<Line>>, String> {
    let written = spoken(lines);
    let words: Vec<String> = written.iter().map(|w| w.1.clone()).collect();
    let route = crate::aligner::route(&words.concat());
    if words.is_empty() || route == crate::aligner::Route::Neither {
        return Ok(None);
    }
    STOP.store(false, Relaxed);
    // The aligner is heavy work like Whisper: it waits its turn behind the song's beats.
    let Some(_turn) = crate::background::turn_while(crate::background::Work::Words, going) else {
        return Err("stopped".into());
    };
    let began = std::time::Instant::now();
    let samples = vocals(path)?;
    let read = began.elapsed();
    report(Stage::Listening(0));
    let levels = crate::vocals::cached(path);
    let told = |p| report(Stage::Listening(p));
    let Some(times) = crate::aligner::times(&samples, levels.as_deref(), crate::vocals::RATE, &words, &going, &told)?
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
    Ok(Some(lay(lines, &written, times)))
}

/// The tag of lyrics whose times this app has held against the track, so that it doesn't again.
/// Raised when the check grows stricter, so files passed by an older one are heard again.
pub const CHECKED: &str = "[re:DJ Sugar checked 3]";

/// How far, in seconds, lyrics that came with times may be from the singing and be left as they are.
const CLOSE: f64 = 0.2;
/// And how far the lines at any one place may be.
const FAR: f64 = 1.0;
/// Within this of the singing at every place, lyrics are at most moved as they stand, never set anew.
const NEAR: f64 = 0.3;
/// How finely the ear places a word: places that disagree by less on the whole say nothing.
const HEARD_FINELY: f64 = 0.12;
/// How many lines are listened for at each of the places lyrics are checked at.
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
    /// They are not what is sung, as far as could be made out.
    Wrong,
}

/// How far, in seconds, lyrics may be taken to sit from the track's vocals, and the speeds they may be off by
/// (a video cut at 25 frames a second runs a twenty-fourth short).
const REACH: f64 = 45.0;

/// Where `lines`, timed for another recording of the song, sit on this one's vocals: the `(speed, offset)` that
/// puts them over the most singing, as `time * speed + offset`. None when they are on it already, or no fit is
/// clear. `levels` are the vocal levels, `rate` a second.
pub fn by_voice(lines: &[Line], levels: &[u8], rate: f64) -> Option<(f64, f64)> {
    let timed: Vec<(f64, f64)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let from = l.start?;
            let next = lines[i + 1..].iter().find_map(|n| n.start).unwrap_or(f64::INFINITY);
            let long = (l.text.chars().count() as f64 * 0.07).clamp(1.5, 6.0);
            Some((from, from + long.min(next - from).max(0.5)))
        })
        .collect();
    if timed.len() < 8 || levels.len() < (rate * 30.0) as usize || rate <= 0.0 {
        return None;
    }
    let mean = levels.iter().map(|&v| f64::from(v)).sum::<f64>() / levels.len() as f64 / 255.0;
    // Running totals of how much more vocal than usual the track is, so a stretch is summed in two reads.
    let mut total = Vec::with_capacity(levels.len() + 1);
    total.push(0.0);
    for &v in levels {
        total.push(total[total.len() - 1] + f64::from(v) / 255.0 - mean);
    }
    let at = |t: f64| ((t * rate).round().max(0.0) as usize).min(levels.len());
    let sung = |speed: f64, offset: f64| -> f64 {
        // A line is over singing, and is not over what comes just before it: it starts where the voice does.
        timed
            .iter()
            .map(|&(a, b)| {
                let (a, b) = (a * speed + offset, b * speed + offset);
                total[at(b)] - total[at(a)] - 0.5 * (total[at(a)] - total[at(a - 1.0)])
            })
            .sum()
    };
    let covered: f64 = timed.iter().map(|&(a, b)| b - a).sum::<f64>() * rate;
    let here = sung(1.0, 0.0);
    let (mut best, mut fit) = (here, (1.0, 0.0));
    // Strokes of the 25 fps kind, and every half second of offset first, then the best of them finely.
    let speeds: Vec<f64> = (-20..=20).map(|k| 1.0 + f64::from(k) * 0.0025).collect();
    let mut tried: Vec<(f64, f64, f64)> = Vec::new();
    for &speed in &speeds {
        let mut offset = -REACH;
        while offset <= REACH {
            // A fit far from the lyrics as given must earn it.
            let cost = covered * (offset.abs() * 0.002 + (speed - 1.0).abs() * 2.0);
            tried.push((sung(speed, offset) - cost, speed, offset));
            offset += 0.5;
        }
    }
    tried.sort_by(|a, b| b.0.total_cmp(&a.0));
    for &(_, speed, offset) in tried.iter().take(6) {
        for step in -10..=10 {
            let offset = offset + f64::from(step) * 0.05;
            let cost = covered * (offset.abs() * 0.002 + (speed - 1.0).abs() * 2.0);
            let score = sung(speed, offset) - cost;
            if score > best {
                best = score;
                fit = (speed, offset);
            }
        }
    }
    // Clear when it puts clearly more of the lines over singing than they were, as a share of the time they take.
    (fit != (1.0, 0.0) && (best - here) / covered >= 0.12).then_some(fit)
}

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

/// Holds timed lyrics against the track at `path` (they can drift, or be off by what a video adds), setting words
/// where they are heard. `moved` is the lines shifted by the parts known not to be the song. DJ Sugar's own aligner
/// tells first, in seconds on the NPU; Whisper listens only where it can't tell.
pub fn check_words(path: &Path, lines: &[Line], moved: Option<&[Line]>, report: Report) -> Result<Checked, String> {
    let began = std::time::Instant::now();
    STOP.store(false, Relaxed);
    let checked = (|| {
        if crate::aligner::ctc_ready() {
            match by_aligner_check(path, lines, &report) {
                Ok(Some(checked)) => return Ok(checked),
                Ok(None) => {}
                Err(e) => crate::note(&format!("lyrics check: the aligner failed ({e})")),
            }
            // Out of the turn the check waits for its own again, and must not give way to itself.
            CHECKING.store(false, Relaxed);
            if !going() || GAVE_WAY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some() {
                return Err("stopped".to_string());
            }
            crate::note("lyrics check: the aligner can't tell; Whisper listens");
        }
        let told = report.clone();
        listen(path, report, |ear, samples| {
            // Under the turn: waiting for it, the check would give way to itself.
            *GAVE_WAY.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            CHECKING.store(true, Relaxed);
            // Lines put right as they stand have their words only spread along them: those are then listened for.
            Ok(match lines_checked(path, lines, moved, ear, samples, &told)? {
                // Lines found right need only their words placed, a listen as long as the song: worth it on a cool
                // phone only. Warm, the words stay spread along their lines, which shows them well enough.
                Checked::Right if crate::background::heat() > 0 => {
                    crate::note(
                        "lyrics: the lines are right; their words stay spread, the phone too warm to listen for them",
                    );
                    Checked::Right
                }
                Checked::Right => by_word(ear, samples, lines)?.map_or(Checked::Right, Checked::Placed),
                Checked::Mended(set) => Checked::Mended(by_word(ear, samples, &set)?.unwrap_or(set)),
                other => other,
            })
        })
    })();
    CHECKING.store(false, Relaxed);
    // Given way, what was heard is not taken for a check: the lyrics are checked again when the track next loads.
    match GAVE_WAY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
        Some(to) => Err(format!("the check gave way to {to} after {:.0} s", began.elapsed().as_secs_f64())),
        None => checked,
    }
}

/// [`check_words`] by the CTC aligner: where it hears each line start is held against the lyrics ([`agreed`]).
/// None where it can't be used or can't tell: it lays any words somewhere, so another song's are told by not
/// landing where their lines say, and Whisper then listens.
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
    let Some(times) = crate::aligner::times(&samples, levels.as_deref(), crate::vocals::RATE, &words, &going, &told)?
    else {
        return Ok(None);
    };
    let checked = agreed(lines, &lay(lines, &written, times));
    let said = match &checked {
        Some(Checked::Right) => "right",
        Some(Checked::Placed(_)) => "right, words placed",
        Some(Checked::Mended(_)) => "moved as a whole",
        _ => "not where its lines say",
    };
    crate::note(&format!("lyrics check: the aligner heard them {said} in {} ms", began.elapsed().as_millis()));
    report(Stage::Listening(100));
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

/// `lines`, timed by line only, with each word where the aligner `heard` it: as [`by_word`] does with Whisper.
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

/// `lines` timed by line only, with each word where it is heard: the lines stay where they are, but for a first
/// word clearly heard elsewhere. A line the ear places far from its time keeps its words spread. None when the
/// lines have word times already, or none was heard.
fn by_word(ear: &Ear, samples: &[f32], lines: &[Line]) -> Result<Option<Vec<Line>>, String> {
    if lines.iter().any(|l| !l.words.is_empty()) {
        return Ok(None);
    }
    let spread = worded(lines);
    let known: Vec<(&str, f64)> =
        spread.iter().flat_map(|l| l.words.iter().map(|w| (w.text.as_str(), w.start))).collect();
    if known.is_empty() {
        return Ok(None);
    }
    let found = ear.place(samples, &known, &|_| going())?;
    let mut out = lines.to_vec();
    let (mut k, mut heard) = (0, 0usize);
    for (i, line) in spread.iter().enumerate() {
        let n = line.words.len();
        let times = &found[k..k + n];
        k += n;
        let (Some(start), Some(&first)) = (line.start, times.first()) else { continue };
        let until = lines[i + 1..].iter().find_map(|l| l.start).unwrap_or(f64::INFINITY);
        if (first - start).abs() > OWN_LINE || times.last().is_some_and(|&t| t >= until) {
            continue;
        }
        let mut at = if (first - start).abs() < HEARD_FINELY { start } else { first };
        out[i].start = Some(at);
        out[i].words = line
            .words
            .iter()
            .zip(times)
            .enumerate()
            .map(|(w, (word, &t))| {
                if w > 0 {
                    at = t.max(at + 0.04);
                }
                Word { start: at, text: word.text.clone() }
            })
            .collect();
        heard += 1;
    }
    crate::note(&format!("lyrics: the words of {heard} of {} lines are set where they are heard", spread.len()));
    Ok((heard > 0).then_some(out))
}

/// What [`check_words`] finds of the lines as they stand, before their words are listened for.
fn lines_checked(
    path: &Path,
    lines: &[Line],
    moved: Option<&[Line]>,
    ear: &Ear,
    samples: &[f32],
    told: &Report,
) -> Result<Checked, String> {
    // The cheap tellings come first: each is a handful of short listens, where hearing the whole track is the
    // length of the track.
    let (fine, places) = measured(ear, samples, &worded(lines), false)?;
    // Close everywhere, they may still be early or late by the same little everywhere: that is taken out.
    let lean = |places: &[(f64, f64)]| {
        let mut by: Vec<f64> = places.iter().map(|(said, heard)| heard - said).collect();
        by.sort_by(f64::total_cmp);
        by.get(by.len() / 2).map_or(0.0, |&m| (m + by[(by.len() - 1) / 2]) / 2.0)
    };
    if fine && lean(&places).abs() < HEARD_FINELY {
        return Ok(Checked::Right);
    }
    told(Stage::Listening(20));
    let off: Vec<String> = places.iter().map(|(said, heard)| format!("{:+.2} at {said:.0} s", heard - said)).collect();
    crate::note(&format!("lyrics check: off by {}", off.join(", ")));
    // Near everywhere, the places only say how finely the ear places a word: times a person set are not
    // moved for that. Where they agree on which way, the lines are moved by that much and no more.
    let by: Vec<f64> = places.iter().map(|(said, heard)| heard - said).collect();
    // The middle of them, so that one place heard a little further off does not send the rest elsewhere.
    let shift = lean(&places);
    if !by.is_empty() && by.iter().all(|o| (o - shift).abs() <= NEAR && o.abs() <= 2.0 * NEAR) {
        if shift.abs() < HEARD_FINELY {
            return Ok(Checked::Right);
        }
        let set = retimed(lines, 1.0, shift);
        if right(ear, samples, &worded(&set))? {
            return Ok(Checked::Mended(set));
        }
    }
    if fine {
        return Ok(Checked::Right);
    }
    // Moved or stretched as a whole, as most are: the four places say by how much, in a few seconds.
    if let Some((speed, offset)) = fitted(&places) {
        let set = retimed(lines, speed, offset);
        if right(ear, samples, &worded(&set))? {
            return Ok(Checked::Mended(set));
        }
    }
    if let Some(moved) = moved {
        if right(ear, samples, &worded(moved))? {
            return Ok(Checked::Mended(moved.to_vec()));
        }
    }
    // Where the voice is says how far off they are, even in a language the model barely makes out.
    let voiced: Option<Vec<Line>> = crate::vocals::analyse(path, None, going)
        .ok()
        .and_then(|levels| by_voice(lines, &levels, crate::vocals::RATE))
        .map(|(speed, offset)| retimed(lines, speed, offset));
    told(Stage::Listening(30));
    if let Some(set) = &voiced {
        if right(ear, samples, &worded(set))? {
            return Ok(Checked::Mended(set.clone()));
        }
    }
    match mend(ear, samples, lines, &|stage| told(stage))? {
        Some(lines) => Ok(Checked::Mended(lines)),
        None => Ok(Checked::Wrong),
    }
}

/// `lines` with each word given a time, spread over its line where the lyrics time lines only.
fn worded(lines: &[Line]) -> Vec<Line> {
    let mut worded = lines.to_vec();
    for i in 0..worded.len() {
        let until = lines[i + 1..].iter().find_map(|l| l.start);
        let words = lines[i].word_times(until);
        worded[i].words = words.into_iter().map(|(start, _, text)| Word { start, text }).collect();
    }
    worded
}

/// Whether the lines are sung where they say, going by four places along the track: close on the whole, and
/// at none of them far off, as they are from where a video puts something into the song. Lyrics too short
/// to tell are taken to be.
fn right(ear: &Ear, samples: &[f32], worded: &[Line]) -> Result<bool, String> {
    Ok(measured(ear, samples, worded, true)?.0)
}

/// As [`right`], with where each place's lines say they are sung and where they are heard (their medians):
/// lyrics only moved or stretched as a whole are put right by these alone. With `early`, a place far off
/// ends it there, as all that is wanted is whether they are right.
fn measured(ear: &Ear, samples: &[f32], worded: &[Line], early: bool) -> Result<(bool, Vec<(f64, f64)>), String> {
    let sung: Vec<usize> = (0..worded.len()).filter(|&i| !worded[i].words.is_empty()).collect();
    if sung.len() < SAMPLE * 3 {
        return Ok((true, Vec::new()));
    }
    let mut all = Vec::new();
    let mut places = Vec::new();
    let mut far = false;
    for part in [1, 3, 5, 7] {
        let from = (sung.len() * part / 8).min(sung.len() - SAMPLE);
        let known: Vec<(&str, f64)> = sung[from..from + SAMPLE]
            .iter()
            .flat_map(|&i| worded[i].words.iter().map(|w| (w.text.as_str(), w.start)))
            .collect();
        // Each window asks whether to go on: a check gives way within one of them.
        let found = ear.place(samples, &known, &|_| going())?;
        let (mut word, mut off, mut said, mut heard) = (0, Vec::new(), Vec::new(), Vec::new());
        for &i in &sung[from..from + SAMPLE] {
            off.push((found[word] - known[word].1).abs());
            said.push(known[word].1);
            heard.push(found[word]);
            word += worded[i].words.len();
        }
        let median = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        places.push((median(&mut said), median(&mut heard)));
        if median(&mut off) > FAR {
            far = true;
            if early {
                return Ok((false, places));
            }
        }
        all.extend(off);
    }
    all.sort_by(f64::total_cmp);
    Ok((!far && all[all.len() / 2] <= CLOSE, places))
}

/// [`line_through`] all the places, else through all but one: a listen can land on a chorus sung again elsewhere.
fn fitted(places: &[(f64, f64)]) -> Option<(f64, f64)> {
    line_through(places).or_else(|| {
        (0..places.len()).find_map(|k| {
            let rest: Vec<(f64, f64)> = places.iter().enumerate().filter(|&(i, _)| i != k).map(|(_, &p)| p).collect();
            line_through(&rest)
        })
    })
}

/// The speed and offset that take where the places' lines say they are sung to where they are heard, when one
/// line through all of them does (none of them off it by more than [`CLOSE`] twice over).
fn line_through(places: &[(f64, f64)]) -> Option<(f64, f64)> {
    if places.len() < 3 {
        return None;
    }
    let n = places.len() as f64;
    let (mx, my) = (places.iter().map(|p| p.0).sum::<f64>() / n, places.iter().map(|p| p.1).sum::<f64>() / n);
    let sxx: f64 = places.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let sxy: f64 = places.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    if sxx < 1.0 {
        return None;
    }
    let speed = sxy / sxx;
    let offset = my - speed * mx;
    let fits = (0.9..1.1).contains(&speed) && places.iter().all(|p| (p.0 * speed + offset - p.1).abs() <= 2.0 * CLOSE);
    fits.then_some((speed, offset))
}

/// Lines whose times are off, found again: the words are followed through the whole track from its start, as
/// lyrics with no times are, then held against what is sung there. None when they are not what is sung.
fn mend(ear: &Ear, samples: &[f32], lines: &[Line], told: &dyn Fn(Stage)) -> Result<Option<Vec<Line>>, String> {
    let written = spoken(lines);
    let words: Vec<&str> = written.iter().map(|w| w.1.as_str()).collect();
    if words.is_empty() {
        return Ok(None);
    }
    // The lines are shown as they are set, as when timed from nothing.
    let times = ear.follow(samples, &words, 0.0, &|so_far| {
        told(Stage::Listening(30 + (so_far.len() * 60 / words.len()) as i32));
        if !so_far.is_empty() && so_far.len() < words.len() {
            told(Stage::Timed(lay(lines, &written, partial(so_far, words.len()))));
        }
        going()
    })?;
    // A dozen words at five places along the track, where they were followed to.
    let sample: Vec<(&str, f64)> = (1..=5)
        .flat_map(|part| {
            let from = words.len() * part / 7;
            (from..(from + FIT_WORDS).min(words.len())).map(|k| (words[k], times[k]))
        })
        .collect();
    let fit = ear.fit(samples, &sample)?;
    told(Stage::Listening(100));
    crate::note(&format!("lyrics check: the words fit what is sung by {fit:.2} (another song's below {WRONG_FIT})"));
    Ok((fit >= WRONG_FIT).then(|| gathered(lay(lines, &written, partial(&times, words.len())))))
}

/// How many words are held against what is sung at each place, and the fit below which they are another song's:
/// measured, a song's own words fit by -1.5 to -3, another song's by -5 to -9.
const FIT_WORDS: usize = 12;
const WRONG_FIT: f32 = -4.0;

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

/// Has the model on hand, downloading it if it isn't yet.
pub fn fetch() -> Result<(), String> {
    MODELS.iter().try_for_each(|(name, _)| crate::separation::model_or_fetch(name, &MODELS).map(drop))
}

fn listen<T>(path: &Path, report: Report, work: impl FnOnce(&Ear, &[f32]) -> Result<T, String>) -> Result<T, String> {
    STOP.store(false, Relaxed);
    if MODELS.iter().any(|(name, _)| crate::separation::model(name).is_none()) {
        report(Stage::Downloading);
    }
    let mut files = Vec::new();
    for (name, _) in MODELS {
        files.push(crate::separation::model_or_fetch(name, &MODELS)?);
    }
    let asked = std::time::Instant::now();
    // Called off while queued (the song was left), it never reads the track.
    let Some(_turn) = crate::background::turn_while(crate::background::Work::Words, going) else {
        crate::note("word times: stopped while waiting for their turn");
        return Err("stopped".into());
    };
    let waited = asked.elapsed();
    report(Stage::Listening(0));
    if crate::background::is_low() {
        crate::background::lower_rten_priority();
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // The track is read while the model opens: each waits on its own for the disk and the memory.
        let clock = std::time::Instant::now();
        let (ear, samples) = std::thread::scope(|s| {
            let low = crate::background::is_low();
            let reading = s.spawn(move || {
                if low {
                    crate::background::lower_priority();
                }
                vocals(path)
            });
            let ear = Ear::open(&files[0], &files[1], &files[2], Some(&files[3]));
            let samples = reading.join().unwrap_or_else(|_| Err("reading the track crashed".into()));
            (ear, samples)
        });
        let (ear, samples) = (ear?, samples?);
        crate::note(&format!(
            "whisper: track read and model opened in {} ms, after {} ms waiting for its turn",
            clock.elapsed().as_millis(),
            waited.as_millis()
        ));
        // Kept levels cost nothing; none are found here, which takes as long as listening to a stretch.
        if let Some(levels) = crate::vocals::cached(path) {
            ear.voiced(levels, crate::vocals::RATE);
        }
        work(&ear, &samples)
    }));
    result.unwrap_or_else(|_| Err("the listening model crashed".into()))
}

/// The last track a deck loaded, as it decoded it: listening to it then reads no file.
static GIVEN: std::sync::Mutex<Option<(std::path::PathBuf, std::sync::Arc<crate::Audio>)>> =
    std::sync::Mutex::new(None);

/// Hands over the track at `path` as a deck has decoded it, for the listening that may follow.
pub fn give(path: &Path, audio: std::sync::Arc<crate::Audio>) {
    *GIVEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((path.to_owned(), audio));
}

/// The last sound [`vocals`] made, by the file it read: the aligner, a check and Whisper after it each read and
/// resampled the same track again.
static HEARD_SOUND: std::sync::Mutex<Option<(std::path::PathBuf, std::sync::Arc<Vec<f32>>)>> =
    std::sync::Mutex::new(None);

/// Lets go of the last track handed over and the last vocals heard, read from their files again if wanted.
pub(crate) fn let_go() -> bool {
    let given = GIVEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().is_some();
    HEARD_SOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().is_some() || given
}

/// The track's vocals, mono, at the rate the model listens at.
fn vocals(path: &Path) -> Result<std::sync::Arc<Vec<f32>>, String> {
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
    let sound =
        std::sync::Arc::new(djsugar_separation::resample(&heard, audio.sample_rate, crate::whisper::RATE as u32)?);
    *HEARD_SOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((source, sound.clone()));
    Ok(sound)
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

/// `lines` with their [`spoken`] words timed: each by its `(start, end)` where it has one, the rest spread
/// between the timed words around them by length.
fn lay(lines: &[Line], written: &[(usize, String, String)], mut times: Vec<Option<(f64, f64)>>) -> Vec<Line> {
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
        out.push(Line { start, text: line.text.trim().to_owned(), words, end });
    }
    out
}

#[cfg(test)]
mod tests {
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
        use crate::background::{turn_while, Work};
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
        lay(lines, &written, djsugar_asr::ctc::place(&e, &vocab, &plain).unwrap())
    }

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
        // Another song's lines, timed for it: never passed (Whisper then listens, and puts them aside).
        let other: Vec<&str> = (0..30).map(|k| ["fig", "hij", "jig", "fiji"][k % 4]).collect();
        let theirs = timed(&other, &|k| 3.0 + k as f64 * 3.7 + f64::from((k * 5 % 7) as u32) * 0.5);
        assert_eq!(agreed(&theirs, &heard_by_ctc(&words, at, &theirs)), None);
        // This song's words but timed for another: not passed either.
        let elsewhere = timed(&words, &|k| 3.0 + k as f64 * 3.7 + f64::from((k * 5 % 7) as u32) * 0.5);
        assert_eq!(agreed(&elsewhere, &heard_by_ctc(&words, at, &elsewhere)), None);
    }

    #[test]
    fn fits_past_one_place_heard_at_a_chorus_elsewhere() {
        let places = [(30.0, 29.82), (59.0, 82.6), (91.0, 90.77), (131.0, 130.61)];
        let (speed, offset) = fitted(&places).unwrap();
        assert!((speed - 1.0).abs() < 0.01 && (-0.5..0.0).contains(&offset), "{speed} {offset}");
        let scattered = [(34.0, 35.0), (79.0, 80.53), (117.0, 132.29), (174.0, 170.91)];
        assert_eq!(fitted(&scattered), None);
    }

    use super::*;

    #[test]
    fn lines_over_the_wrong_stretches_are_found_by_the_voice() {
        // A track sung in stretches of 4 s from 10 s, at gaps that never repeat; its lyrics came 9.3 s early and a
        // 24th short.
        let rate = 40.0;
        let mut levels = vec![0u8; (rate * 400.0) as usize];
        let (mut t, mut right) = (10.0, Vec::new());
        for i in 0..30u32 {
            right.push(t);
            for k in 0..(4.0 * rate) as usize {
                levels[(t * rate) as usize + k] = 255;
            }
            t += 4.0 + 1.0 + f64::from(i * i * 7 % 11) * 0.45;
        }
        let given = |t: f64| (t - 9.3) / (25.0 / 24.0);
        let line = |t: f64| Line { start: Some(given(t)), text: "la la la la la la".into(), ..Line::default() };
        let lines: Vec<Line> = right.iter().map(|&t| line(t)).collect();
        let (speed, offset) = by_voice(&lines, &levels, rate).expect("a fit");
        let mended = retimed(&lines, speed, offset);
        for (m, &t) in mended.iter().zip(&right) {
            assert!((m.start.unwrap() - t).abs() < 0.6, "{} vs {t}", m.start.unwrap());
        }
        // Lines already on the singing are left alone.
        let on: Vec<Line> = right.iter().map(|&t| Line { start: Some(t + 0.3), ..line(t) }).collect();
        assert_eq!(by_voice(&on, &levels, rate), None);
    }

    fn line(text: &str) -> Line {
        Line { text: text.into(), ..Line::default() }
    }

    /// Run as [`lands_on_marked_words`]: the words given with no times at all, followed through each track by
    /// Whisper as the app does without an NPU; prints how far off the marks and how long each track took.
    #[test]
    #[ignore = "the model files and marked tracks of one's own"]
    fn follows_marked_words() {
        let Some(folder) = std::env::var_os("DJSUGAR_MARKED") else { return };
        let mut tracks: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).collect();
        tracks.retain(|p| p.extension().is_some_and(|e| e == "mp3"));
        tracks.sort();
        let mut all: Vec<f64> = Vec::new();
        for track in tracks {
            let text = std::fs::read_to_string(track.with_extension("txt")).unwrap();
            let lines: Vec<Line> = text.lines().filter(|l| !l.trim().is_empty()).map(line).collect();
            let marks = std::fs::read_to_string(track.with_extension("csv")).unwrap();
            let marks: Vec<f64> = marks.lines().skip(1).filter_map(|l| l.split(',').next()?.parse().ok()).collect();
            let name = track.file_stem().unwrap().to_str().unwrap().to_owned();
            let began = std::time::Instant::now();
            let first = std::cell::Cell::new(None);
            let timed = listen(&track, std::sync::Arc::new(|_| ()), |ear, samples| {
                let written = spoken(&lines);
                let words: Vec<&str> = written.iter().map(|w| w.1.as_str()).collect();
                let times = ear.follow(samples, &words, 0.0, &|so_far| {
                    if !so_far.is_empty() && first.get().is_none() {
                        first.set(Some(began.elapsed()));
                    }
                    true
                })?;
                Ok(gathered(lay(&lines, &written, partial(&times, words.len()))))
            })
            .unwrap();
            let took = began.elapsed();
            let ours: Vec<f64> = timed.iter().flat_map(|l| l.words.iter().map(|w| w.start)).collect();
            assert_eq!(ours.len(), marks.len(), "{}", track.display());
            let off: Vec<f64> = ours.iter().zip(&marks).map(|(a, b)| a - b).collect();
            if let Some(out) = std::env::var_os("DJSUGAR_OFF") {
                let rows: String = (0..marks.len()).map(|i| format!("{:.2}\t{:.2}\n", marks[i], ours[i])).collect();
                std::fs::write(Path::new(&out).join(track.with_extension("off").file_name().unwrap()), rows).unwrap();
            }
            let first = first.get().unwrap_or(took);
            println!("{}  first {:.1} s, all {:.1} s", report(&off, &name), first.as_secs_f64(), took.as_secs_f64());
            all.extend(off);
        }
        println!("{}", report(&all, "all"));
    }

    /// Run as [`lands_on_marked_words`]: how well each track's own words fit it, at their marked times, against
    /// the next track's words laid over the same times.
    #[test]
    #[ignore = "the model files and marked tracks of one's own"]
    fn tells_a_songs_words_from_other_songs() {
        let Some(folder) = std::env::var_os("DJSUGAR_MARKED") else { return };
        let mut tracks: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).collect();
        tracks.retain(|p| p.extension().is_some_and(|e| e == "mp3"));
        tracks.sort();
        let words = |p: &Path| -> Vec<String> {
            let text = std::fs::read_to_string(p.with_extension("txt")).unwrap();
            text.lines().flat_map(words_of).collect()
        };
        for (i, track) in tracks.iter().enumerate() {
            let marks = std::fs::read_to_string(track.with_extension("csv")).unwrap();
            let marks: Vec<f64> = marks.lines().skip(1).filter_map(|l| l.split(',').next()?.parse().ok()).collect();
            let own = words(track);
            let other = words(&tracks[(i + 1) % tracks.len()]);
            let name = track.file_stem().unwrap().to_str().unwrap().to_owned();
            // A sample as the check takes: five stretches of a dozen words along the track.
            let sample = |w: &[String]| -> Vec<(String, f64)> {
                (1..=5)
                    .flat_map(|part| {
                        let from = marks.len() * part / 7;
                        (from..from + 12).filter_map(|k| Some((w.get(k)?.clone(), *marks.get(k)?)))
                    })
                    .collect()
            };
            let (own, other) = (sample(&own), sample(&other));
            let began = std::time::Instant::now();
            listen(track, std::sync::Arc::new(|_| ()), |ear, samples| {
                let own: Vec<(&str, f64)> = own.iter().map(|(w, t)| (w.as_str(), *t)).collect();
                let other: Vec<(&str, f64)> = other.iter().map(|(w, t)| (w.as_str(), *t)).collect();
                let a = ear.fit(samples, &own)?;
                let b = ear.fit(samples, &other)?;
                println!("{name:32.32} own {a:6.2}  another's {b:6.2}  in {:.1} s", began.elapsed().as_secs_f64());
                Ok(())
            })
            .unwrap();
        }
    }

    /// How far off the marks a run was: the mean and middle distance, the lean, and the share within some bounds.
    /// Run as [`lands_on_marked_words`]: each track's lines are given times that start late and fall further
    /// behind, as lyrics found online can be, and are to come back to where the words were marked.
    #[test]
    #[ignore = "the model files and marked tracks of one's own"]
    fn times_the_check_stages() {
        let Some(folder) = std::env::var_os("DJSUGAR_MARKED") else { return };
        let mut tracks: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).collect();
        tracks.retain(|p| p.extension().is_some_and(|e| e == "mp3"));
        tracks.sort();
        for track in tracks.iter().take(4) {
            let text = std::fs::read_to_string(track.with_extension("txt")).unwrap();
            let marks = std::fs::read_to_string(track.with_extension("csv")).unwrap();
            let marks: Vec<f64> = marks.lines().skip(1).filter_map(|l| l.split(',').next()?.parse().ok()).collect();
            let (mut word, mut right) = (0, Vec::new());
            for text in text.lines().filter(|l| !l.trim().is_empty()) {
                right.push(Line { start: Some(marks[word]), ..line(text) });
                word += words_of(text).len();
            }
            for (late, slow) in [(1.5, 1.0), (0.8, 1.01)] {
                let given: Vec<Line> =
                    right.iter().map(|l| Line { start: l.start.map(|s| s * slow + late), ..l.clone() }).collect();
                give(track, std::sync::Arc::new(crate::decode::decode(track).unwrap()));
                let began = std::time::Instant::now();
                let told: Report = std::sync::Arc::new(|_| ());
                let checked = check_words(track, &given, None, told).unwrap();
                let secs = began.elapsed().as_secs_f64();
                let off = match &checked {
                    Checked::Mended(lines) => {
                        let off: Vec<f64> =
                            lines.iter().zip(&right).map(|(a, b)| a.start.unwrap() - b.start.unwrap()).collect();
                        report(&off, "")
                    }
                    _ => "not mended".into(),
                };
                eprintln!("{} late {late} x{slow}: {secs:.1} s, {off}", track.file_stem().unwrap().to_string_lossy());
            }
        }
    }

    #[test]
    #[ignore = "the model files and marked tracks of one's own"]
    fn mends_lines_that_drift() {
        let Some(folder) = std::env::var_os("DJSUGAR_MARKED") else { return };
        let mut tracks: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).collect();
        tracks.retain(|p| p.extension().is_some_and(|e| e == "mp3"));
        tracks.sort();
        for track in tracks {
            let text = std::fs::read_to_string(track.with_extension("txt")).unwrap();
            let marks = std::fs::read_to_string(track.with_extension("csv")).unwrap();
            let marks: Vec<f64> = marks.lines().skip(1).filter_map(|l| l.split(',').next()?.parse().ok()).collect();
            let name = track.file_stem().unwrap().to_str().unwrap().to_owned();
            let mut word = 0;
            let mut right = Vec::new();
            for text in text.lines().filter(|l| !l.trim().is_empty()) {
                right.push(Line { start: Some(marks[word]), ..line(text) });
                word += words_of(text).len();
            }
            assert_eq!(word, marks.len(), "{}", track.display());
            // The last: a video with twelve seconds of something else in it two thirds of the way through.
            let cases = [
                ("right", 0.0, 1.0, 0.0),
                ("late", 0.4, 1.0, 0.0),
                ("drifting", 0.3, 1.01, 0.0),
                ("cut", 0.0, 1.0, 12.0),
            ];
            for (what, late, slow, cut) in cases {
                let given: Vec<Line> = right
                    .iter()
                    .enumerate()
                    .map(|(i, l)| {
                        let cut = if i * 3 >= right.len() * 2 { cut } else { 0.0 };
                        Line { start: l.start.map(|s| s * slow + late + cut), ..l.clone() }
                    })
                    .collect();
                let mended =
                    listen(&track, std::sync::Arc::new(|_| ()), |ear, samples| mend(ear, samples, &given, &|_| ()))
                        .unwrap();
                let lines = mended.as_deref().unwrap_or(&given);
                let off: Vec<f64> =
                    lines.iter().zip(&right).map(|(a, b)| a.start.unwrap() - b.start.unwrap()).collect();
                let said = if mended.is_some() { "mended" } else { "left" };
                println!("{what:9} {said:7} {}", report(&off, &name));
            }
        }
    }

    fn report(off: &[f64], name: &str) -> String {
        let mut far: Vec<f64> = off.iter().map(|o| o.abs()).collect();
        far.sort_by(f64::total_cmp);
        let n = far.len().max(1) as f64;
        let within = |s: f64| 100.0 * far.iter().filter(|f| **f <= s).count() as f64 / n;
        let mut lean = off.to_vec();
        lean.sort_by(f64::total_cmp);
        format!(
            "{name:32.32} n={:4} mean={:.3} mid={:.3} lean={:+.3} in50={:.0}% in100={:.0}% in200={:.0}% in300={:.0}% in1s={:.0}%",
            far.len(),
            far.iter().sum::<f64>() / n,
            far[far.len() / 2],
            lean[lean.len() / 2],
            within(0.05),
            within(0.1),
            within(0.2),
            within(0.3),
            within(1.0),
        )
    }

    #[test]
    fn splits_a_line_into_words_with_their_spaces() {
        assert_eq!(words_of("Hold the  line"), vec!["Hold ", "the  ", "line"]);
        assert_eq!(words_of(""), Vec::<String>::new());
    }

    #[test]
    fn lays_followed_words_that_read_back_word_timed() {
        let lines = vec![line("Hold the line")];
        let out = lay(&lines, &spoken(&lines), partial(&[1.0, 1.5, 2.0], 3));
        let back = crate::lyrics::parse(&crate::lyrics::to_lrc(&out)).unwrap();
        assert_eq!(back[0].words.len(), 3);
        assert_eq!(back[0].words[1].start, 1.5);
        assert_eq!(back[0].end, Some(2.0 + WORD_LONGEST));
    }

    #[test]
    fn words_not_yet_followed_come_after_those_that_were() {
        let lines = vec![line("Hold the line"), line("and wait")];
        let out = lay(&lines, &spoken(&lines), partial(&[1.0, 1.5], 5));
        let starts: Vec<f64> = out.iter().flat_map(|l| l.words.iter().map(|w| w.start)).collect();
        assert_eq!(starts.len(), 5);
        assert!(starts.windows(2).all(|w| w[0] <= w[1]), "{starts:?}");
        assert!(starts[2] >= 1.5);
    }

    #[test]
    fn a_word_placed_far_ahead_of_its_line_is_brought_up_to_it() {
        let lines = vec![line("Hold the line")];
        let out = gathered(lay(&lines, &spoken(&lines), partial(&[0.0, 20.0, 20.4], 3)));
        assert!(out[0].words[0].start > 19.0 && out[0].words[0].start < 20.0, "{:?}", out[0].words);
        assert_eq!(out[0].start, Some(out[0].words[0].start));
    }
}
