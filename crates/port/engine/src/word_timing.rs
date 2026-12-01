//! Times each word of a track's lyrics by listening to it: Whisper hears the words with their times, and the lyrics the DJ has
//! are lined up with what it heard. Words heard well take its times; those between are spread over the gap by their length. A
//! track with no lyrics is written down instead. The model (OpenAI Whisper base, MIT) is downloaded when first needed.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::lyrics::{Line, Word};
use crate::whisper::Ear;

/// The model: what hears the sound, what writes the words, and the words it knows. Whisper base from
/// `onnx-community/whisper-base_timestamped`, its weights packed by [`crate::packed`]: 78 MB together.
pub const MODELS: [(&str, &str); 3] = [
    ("whisper-base-encoder.onnx", "32485cd13b70b0d2e0f77a6f8829f473ffa532a9d82dd77bda069731b8c27c41"),
    ("whisper-base-decoder.onnx", "48570f25bb75414a3ec14c709fcd66ef2cfb963c97b3da0ad10b04f8da3e9c69"),
    ("whisper-base-tokens.json", "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566"),
];

/// The share of the lyrics' words Whisper must have heard for the times
/// to be trusted.
const ENOUGH: f64 = 0.3;

/// A word Whisper heard, with when.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// Whether Whisper began a line with it.
    pub opens: bool,
}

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
    !STOP.load(Relaxed)
}

/// Where [`time_words`] reports its [`Stage`].
pub type Report = std::sync::Arc<dyn Fn(Stage) + Send + Sync>;

/// Times each word of `lines` by listening to the track at `path` (its vocal stem when it has one, else the
/// mix): placed by Qwen3-ForcedAligner on the phone's NPU where it has one ([`crate::aligner::on_npu`]), else
/// followed through the track by Whisper ([`Ear::follow`]), half a minute at a time, the lines timed so far
/// shown after each ([`Stage::Timed`]). Lines keep their text; each sung line gets its words' times.
pub fn time_words(path: &Path, lines: &[Line], report: Report) -> Result<Vec<Line>, String> {
    if crate::aligner::on_npu() {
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
    if words.is_empty() || !crate::aligner::covers(&words.concat()) {
        return Ok(None);
    }
    STOP.store(false, Relaxed);
    if crate::aligner::MODELS.iter().any(|(name, _)| crate::separation::model(name).is_none()) {
        report(Stage::Downloading);
    }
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
pub const CHECKED: &str = "[re:DJ Sugar checked 2]";

/// How far, in seconds, lyrics that came with times may be from the singing and be left as they are.
const CLOSE: f64 = 0.2;
/// And how far the lines at any one place may be.
const FAR: f64 = 1.0;
/// How many lines are listened for at each of the places lyrics are checked at.
const SAMPLE: usize = 5;
/// How far a line may land from where the lines around it did, in seconds, and still count as found; and the
/// share of lines that must be, for what was heard to be the words that are written.
const AGREES: f64 = 0.7;
const FOUND: f64 = 0.75;

/// What holding timed lyrics against a track found.
#[derive(Clone, Debug, PartialEq)]
pub enum Checked {
    /// The words are sung where they say.
    Right,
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

/// Holds timed lyrics against the track at `path`: they can drift, or be off by what a video adds to the song.
/// Words are then set where they are heard; None when they were right, or aren't what is sung. `moved` is the
/// lines shifted by the parts known not to be the song, taken when that alone puts them right.
pub fn check_words(path: &Path, lines: &[Line], moved: Option<&[Line]>, report: Report) -> Result<Checked, String> {
    let told = report.clone();
    listen(path, report, |ear, samples| {
        // The cheap tellings come first: each is a handful of short listens, where hearing the whole track is the
        // length of the track.
        if right(ear, samples, &worded(lines))? {
            return Ok(Checked::Right);
        }
        told(Stage::Listening(20));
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
        let hear = || {
            ear.hear(samples, &|p| {
                told(Stage::Listening(30 + p / 2));
                going()
            })
        };
        match mend(ear, samples, lines, hear, &|p| told(Stage::Listening(p)))? {
            Some(lines) => Ok(Checked::Mended(lines)),
            // Only lined up with where somebody sings: that says nothing of whether these are the words sung.
            None => Ok(Checked::Wrong),
        }
    })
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
    let sung: Vec<usize> = (0..worded.len()).filter(|&i| !worded[i].words.is_empty()).collect();
    if sung.len() < SAMPLE * 3 {
        return Ok(true);
    }
    let mut all = Vec::new();
    for part in [1, 3, 5, 7] {
        let from = (sung.len() * part / 8).min(sung.len() - SAMPLE);
        let known: Vec<(&str, f64)> = sung[from..from + SAMPLE]
            .iter()
            .flat_map(|&i| worded[i].words.iter().map(|w| (w.text.as_str(), w.start)))
            .collect();
        let found = ear.place(samples, &known, false, &|_| true)?;
        let (mut word, mut off) = (0, Vec::new());
        for &i in &sung[from..from + SAMPLE] {
            off.push((found[word] - known[word].1).abs());
            word += worded[i].words.len();
        }
        off.sort_by(f64::total_cmp);
        if off[SAMPLE / 2] > FAR {
            return Ok(false);
        }
        all.extend(off);
    }
    all.sort_by(f64::total_cmp);
    Ok(all[all.len() / 2] <= CLOSE)
}

fn mend(
    ear: &Ear,
    samples: &[f32],
    lines: &[Line],
    hear: impl FnOnce() -> Result<Vec<Heard>, String>,
    told: &dyn Fn(i32),
) -> Result<Option<Vec<Line>>, String> {
    let mut worded = worded(lines);
    let sung: Vec<usize> = (0..worded.len()).filter(|&i| !worded[i].words.is_empty()).collect();
    // Off: the words are found by what is sung, wherever in the track that is, and whatever else is in it.
    let plain: Vec<Line> = lines.iter().map(|l| Line { text: l.text.clone(), ..Line::default() }).collect();
    if let Ok(mut timed) = align(&plain, &hear()?) {
        place(ear, samples, &mut timed, false, &|p| told(70 + p * 3 / 10))?;
        // The whole track heard tells better than four places did: lines that came as near as this are kept.
        let off: Vec<f64> = sung.iter().filter_map(|&i| Some((timed[i].start? - lines[i].start?).abs())).collect();
        let mut all = off.clone();
        all.sort_by(f64::total_cmp);
        let far = off.windows(SAMPLE).any(|run| {
            let mut run = run.to_vec();
            run.sort_by(f64::total_cmp);
            run[SAMPLE / 2] > FAR
        });
        let near = !all.is_empty() && all[all.len() / 2] <= CLOSE && !far;
        return Ok((!near).then_some(timed));
    }
    // Too few were made out for that: they are followed from where they were said to be.
    place(ear, samples, &mut worded, true, &|p| told(70 + p * 3 / 10))?;
    let found = agree(lines, &mut worded, &sung);
    Ok((found as f64 >= sung.len() as f64 * FOUND).then_some(worded))
}

/// Moves each line of `worded` that landed far from where those around it did, going by where `lines` had
/// them, as they moved instead: it wasn't found. How many of the `sung` lines were.
fn agree(lines: &[Line], worded: &mut [Line], sung: &[usize]) -> usize {
    // Only lines with a time on both sides say anything about how far they moved.
    let sung: Vec<(usize, f64)> = sung.iter().filter_map(|&i| Some((i, worded[i].start? - lines[i].start?))).collect();
    let moved: Vec<f64> = sung.iter().map(|s| s.1).collect();
    let mut found = 0;
    for (n, &(i, _)) in sung.iter().enumerate() {
        let mut around = moved[n.saturating_sub(3)..(n + 4).min(moved.len())].to_vec();
        around.sort_by(f64::total_cmp);
        let back = around[around.len() / 2] - moved[n];
        if back.abs() <= AGREES {
            found += 1;
            continue;
        }
        let line = &mut worded[i];
        line.start = line.start.map(|s| s + back);
        line.end = line.end.map(|e| e + back);
        line.words.iter_mut().for_each(|w| w.start += back);
    }
    let mut last = 0.0f64;
    for word in worded.iter_mut().flat_map(|l| l.words.iter_mut()) {
        last = word.start.max(last);
        word.start = last;
    }
    for line in worded.iter_mut().filter(|l| !l.words.is_empty()) {
        line.start = Some(line.words[0].start);
    }
    settle(worded);
    found
}

/// Listens again for the words of `timed`, now that about when each is sung is known, and sets each where the
/// model is found listening for it.
fn place(ear: &Ear, samples: &[f32], timed: &mut [Line], follow: bool, told: &dyn Fn(i32)) -> Result<(), String> {
    let known: Vec<(&str, f64)> =
        timed.iter().flat_map(|l| l.words.iter().map(|w| (w.text.as_str(), w.start))).collect();
    let placed = ear.place(samples, &known, follow, &|p| {
        told(p);
        going()
    })?;
    let mut placed = placed.into_iter();
    let mut last = 0.0f64;
    for line in timed.iter_mut().filter(|l| !l.words.is_empty()) {
        for (word, found) in line.words.iter_mut().zip(&mut placed) {
            last = found.max(last);
            word.start = last;
        }
        line.start = line.words.first().map(|w| w.start);
        line.end = line.end.map(|e| e.max(last));
    }
    settle(timed);
    Ok(())
}

/// Keeps the lines whose words weren't made out between their neighbours, which have just moved.
fn settle(timed: &mut [Line]) {
    let mut next = f64::INFINITY;
    for line in timed.iter_mut().rev() {
        if line.words.is_empty() {
            line.start = line.start.map(|s| s.min(next));
        }
        next = line.start.unwrap_or(next);
    }
    let mut last = 0.0f64;
    for line in timed.iter_mut() {
        if line.words.is_empty() {
            line.start = line.start.map(|s| s.max(last));
        }
        last = line.start.unwrap_or(last);
    }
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

/// The words Whisper hears in the track at `path`.
pub fn hear(path: &Path, report: Report) -> Result<Vec<Heard>, String> {
    let told = report.clone();
    listen(path, report, |ear, samples| {
        ear.alone();
        ear.hear(samples, &|p| {
            told(Stage::Listening(p));
            going()
        })
    })
}

/// Has the model on hand, downloading it if it isn't yet.
pub fn fetch() -> Result<(), String> {
    MODELS.iter().try_for_each(|(name, _)| crate::separation::model_or_fetch(name, &MODELS).map(drop))?;
    crate::aligner::MODELS
        .iter()
        .try_for_each(|(n, _)| crate::separation::model_or_fetch(n, &crate::aligner::MODELS).map(drop))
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
    let samples = vocals(path)?;
    let _heavy = crate::background::heavy();
    report(Stage::Listening(0));
    if crate::background::is_low() {
        crate::background::lower_rten_priority();
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let ear = Ear::open(&files[0], &files[1], &files[2])?;
        // Kept levels cost nothing; none are found here, which takes as long as listening to a stretch.
        if let Some(levels) = crate::vocals::cached(path) {
            ear.voiced(levels, crate::vocals::RATE);
        }
        work(&ear, &samples)
    }));
    result.unwrap_or_else(|_| Err("the listening model crashed".into()))
}

/// The track's vocals, mono, at the rate the model listens at.
fn vocals(path: &Path) -> Result<Vec<f32>, String> {
    use crate::stems::StemSource;
    let source = match crate::stems::find(path) {
        Some(StemSource::Files(files)) if files.len() == 4 => files[3].clone(),
        _ => path.to_owned(),
    };
    let audio = crate::decode::decode(&source)?;
    let mono: Vec<f32> = audio.decoded_chunks().flatten().map(|f| (f[0] + f[1]) * 0.5).collect();
    djsugar_separation::resample(&mono, audio.sample_rate, crate::whisper::RATE as u32)
}

fn plain(word: &str) -> String {
    word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// How well two plain words match: 2 the same, 1 close (a letter or two
/// off, as Whisper hears "gonna" for "going"), else none.
fn likeness(a: &str, b: &str) -> i32 {
    if a == b {
        return 2;
    }
    let (n, m) = (a.chars().count(), b.chars().count());
    if n < 3 || m < 3 {
        return -1;
    }
    let distance = edit_distance(a, b);
    if distance * 3 <= n.max(m) {
        1
    } else {
        -1
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (diagonal + usize::from(ca != *cb)).min(row[j] + 1).min(row[j + 1] + 1);
            diagonal = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// Which heard word each written word matches, if any: the best global
/// alignment of the two (Needleman-Wunsch), where a skipped word on
/// either side costs 1.
fn matches(written: &[String], heard: &[String]) -> Vec<Option<usize>> {
    let (n, m) = (written.len(), heard.len());
    let width = m + 1;
    let mut score = vec![0i32; (n + 1) * width];
    for i in 0..=n {
        score[i * width] = -(i as i32);
    }
    for (j, s) in score.iter_mut().enumerate().take(width) {
        *s = -(j as i32);
    }
    for i in 1..=n {
        for j in 1..=m {
            let pair = score[(i - 1) * width + j - 1] + likeness(&written[i - 1], &heard[j - 1]);
            let skip = (score[(i - 1) * width + j]).max(score[i * width + j - 1]) - 1;
            score[i * width + j] = pair.max(skip);
        }
    }
    let mut out = vec![None; n];
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let here = score[i * width + j];
        let like = likeness(&written[i - 1], &heard[j - 1]);
        if like > 0 && here == score[(i - 1) * width + j - 1] + like {
            out[i - 1] = Some(j - 1);
            i -= 1;
            j -= 1;
        } else if here == score[(i - 1) * width + j] - 1 {
            i -= 1;
        } else if here == score[i * width + j - 1] - 1 {
            j -= 1;
        } else {
            i -= 1;
            j -= 1;
        }
    }
    out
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

/// Lines `lines` up with the words Whisper heard and gives each sung line
/// its words' times. Errors when too few of the words were heard to trust.
pub fn align(lines: &[Line], heard: &[Heard]) -> Result<Vec<Line>, String> {
    let written = spoken(lines);
    let heard_plain: Vec<String> = heard.iter().map(|h| plain(&h.text)).collect();
    let keys: Vec<String> = written.iter().map(|w| w.2.clone()).collect();
    let found = matches(&keys, &heard_plain);
    let counted = keys.iter().filter(|k| !k.is_empty()).count();
    let hit = found.iter().filter(|f| f.is_some()).count();
    if counted == 0 || (hit as f64) < counted as f64 * ENOUGH {
        return Err("Whisper couldn't make out enough of the words".into());
    }
    let times = found.iter().map(|f| f.map(|j| (heard[j].start, heard[j].end.max(heard[j].start)))).collect();
    Ok(lay(lines, &written, times))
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

/// A pause this long starts a new line.
const LINE_GAP: f64 = 0.8;
/// A pause this long leaves a break between verses.
const VERSE_GAP: f64 = 5.0;
/// A line this long breaks at its next word.
const LINE_CHARS: usize = 64;

/// Groups heard words into lines: at a pause, after a sentence ends, or
/// when a line runs long; a long pause leaves an empty line between verses.
pub fn lines_from(heard: &[Heard]) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut words: Vec<Word> = Vec::new();
    let mut chars = 0;
    let mut end = 0.0;
    let close = |lines: &mut Vec<Line>, words: &mut Vec<Word>, end: f64| {
        if words.is_empty() {
            return;
        }
        let text: String = words.iter().map(|w| w.text.as_str()).collect();
        lines.push(Line {
            start: Some(words[0].start),
            text: text.trim().to_owned(),
            words: std::mem::take(words),
            end: Some(end),
        });
    };
    for h in heard {
        let text = h.text.trim();
        if plain(text).is_empty() {
            continue;
        }
        if !words.is_empty() {
            let gap = h.start - end;
            let sentence = words.last().is_some_and(|w| w.text.trim_end().ends_with(['.', '?', '!']));
            if gap >= LINE_GAP || sentence || h.opens || chars >= LINE_CHARS {
                close(&mut lines, &mut words, end);
                chars = 0;
                if gap >= VERSE_GAP {
                    lines.push(Line { start: Some(end), ..Line::default() });
                }
            }
        }
        if let Some(last) = words.last_mut() {
            last.text.push(' ');
        }
        words.push(Word { start: h.start.max(end), text: text.to_owned() });
        chars += text.chars().count() + 1;
        end = h.end.max(h.start).max(end);
    }
    close(&mut lines, &mut words, end);
    lines
}

#[cfg(test)]
mod tests {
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

    fn heard(words: &[(&str, f64)]) -> Vec<Heard> {
        words.iter().map(|(w, t)| Heard { start: *t, end: t + 0.4, text: (*w).into(), opens: false }).collect()
    }

    /// What was heard in `track`, kept beside it from one run to the next unless `DJSUGAR_REHEAR` is set.
    fn kept(track: &Path) -> Vec<Heard> {
        let file = track.with_extension("heard");
        let before = std::fs::read_to_string(&file).ok().filter(|_| std::env::var_os("DJSUGAR_REHEAR").is_none());
        if let Some(text) = before {
            return text
                .lines()
                .filter_map(|l| {
                    let mut p = l.splitn(4, '\t');
                    let (start, end, opens) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()? == "1");
                    Some(Heard { start, end, opens, text: p.next()?.to_owned() })
                })
                .collect();
        }
        let heard = hear(track, std::sync::Arc::new(|_| ())).unwrap();
        let text: String =
            heard.iter().map(|h| format!("{}\t{}\t{}\t{}\n", h.start, h.end, u8::from(h.opens), h.text)).collect();
        std::fs::write(file, text).unwrap();
        heard
    }

    /// Run with `DJSUGAR_MARKED` naming a folder of tracks, each beside its lyrics (`.txt`) and a `.csv` whose first
    /// column is the second every word of them starts at, under a heading.
    #[test]
    #[ignore = "the model files and marked tracks of one's own"]
    fn lands_on_marked_words() {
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
            let mut timed = match align(&lines, &kept(&track)) {
                Ok(timed) => timed,
                Err(why) => {
                    println!("{name:32.32} {why}");
                    continue;
                }
            };
            let starts =
                |timed: &[Line]| timed.iter().flat_map(|l| l.words.iter().map(|w| w.start)).collect::<Vec<_>>();
            let rough = starts(&timed);
            assert_eq!(rough.len(), marks.len(), "{}", track.display());
            listen(&track, std::sync::Arc::new(|_| ()), |ear, samples| place(ear, samples, &mut timed, false, &|_| ()))
                .unwrap();
            let ours = starts(&timed);
            let off: Vec<f64> = ours.iter().zip(&marks).map(|(a, b)| a - b).collect();
            println!("{}", report(&off, &name));
            if let Some(out) = std::env::var_os("DJSUGAR_OFF") {
                let rows: String =
                    (0..marks.len()).map(|i| format!("{:.2}\t{:.2}\t{:.2}\n", marks[i], rough[i], ours[i])).collect();
                std::fs::write(Path::new(&out).join(track.with_extension("off").file_name().unwrap()), rows).unwrap();
            }
            all.extend(off);
        }
        println!("{}", report(&all, "all"));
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

    /// How far off the marks a run was: the mean and middle distance, the lean, and the share within some bounds.
    /// Run as [`lands_on_marked_words`]: each track's lines are given times that start late and fall further
    /// behind, as lyrics found online can be, and are to come back to where the words were marked.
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
                let mended = listen(&track, std::sync::Arc::new(|_| ()), |ear, samples| {
                    mend(ear, samples, &given, || Ok(kept(&track)), &|_| ())
                })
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
    fn lines_not_made_out_stay_between_their_neighbours() {
        let at = |start: f64, words: &[f64]| Line {
            start: Some(start),
            words: words.iter().map(|&start| Word { start, text: "a".into() }).collect(),
            ..line("a")
        };
        let mut timed = [at(25.2, &[25.2]), at(34.0, &[]), at(33.8, &[33.8]), at(30.0, &[]), at(40.4, &[40.4])];
        settle(&mut timed);
        let starts: Vec<f64> = timed.iter().filter_map(|l| l.start).collect();
        assert_eq!(starts, [25.2, 33.8, 33.8, 33.8, 40.4]);
    }

    #[test]
    fn plain_words_ignore_case_and_marks() {
        assert_eq!(plain("Don't,"), "dont");
        assert_eq!(plain("(Hold"), "hold");
        assert_eq!(likeness("hold", "hold"), 2);
        assert_eq!(likeness("lovin", "loving"), 1);
        assert_eq!(likeness("the", "a"), -1);
    }

    #[test]
    fn splits_a_line_into_words_with_their_spaces() {
        assert_eq!(words_of("Hold the  line"), vec!["Hold ", "the  ", "line"]);
        assert_eq!(words_of(""), Vec::<String>::new());
    }

    #[test]
    fn times_the_words_whisper_heard() {
        let lines = vec![line("Hold the line"), line(""), line("Love isn't always on time")];
        let heard = heard(&[
            ("Hold", 10.0),
            ("the", 10.5),
            ("line", 11.0),
            ("love", 14.0),
            ("isn't", 14.5),
            ("always", 15.0),
            ("on", 15.6),
            ("time", 16.0),
        ]);
        let out = align(&lines, &heard).unwrap();
        assert_eq!(out[0].start, Some(10.0));
        assert_eq!(out[0].words[2].start, 11.0);
        assert_eq!(out[0].end, Some(11.4));
        assert_eq!(out[0].text, "Hold the line");
        // The break starts when the line before ends.
        assert_eq!(out[1].start, Some(11.4));
        assert!(out[1].words.is_empty());
        assert_eq!(out[2].words.len(), 5);
        assert_eq!(out[2].words[4].start, 16.0);
        let joined: String = out[2].words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(joined, "Love isn't always on time");
    }

    #[test]
    fn spreads_words_whisper_missed_between_those_it_heard() {
        let lines = vec![line("Hold the line, love isn't always on time")];
        // Whisper missed "love isn't always".
        let heard = heard(&[("hold", 10.0), ("the", 10.5), ("line", 11.0), ("on", 14.0), ("time", 14.5)]);
        let out = align(&lines, &heard).unwrap();
        let starts: Vec<f64> = out[0].words.iter().map(|w| w.start).collect();
        assert_eq!(starts[2], 11.0);
        assert_eq!(starts[6], 14.0);
        // "love" starts when "line" ends; the three missed words fill the gap in order.
        assert!((starts[3] - 11.4).abs() < 1e-9);
        assert!(starts[3] < starts[4] && starts[4] < starts[5] && starts[5] < 14.0);
    }

    #[test]
    fn skips_words_whisper_heard_that_are_not_in_the_lyrics() {
        let lines = vec![line("Hold the line")];
        let heard = heard(&[("yeah", 9.0), ("hold", 10.0), ("uh", 10.2), ("the", 10.5), ("line", 11.0)]);
        let out = align(&lines, &heard).unwrap();
        let starts: Vec<f64> = out[0].words.iter().map(|w| w.start).collect();
        assert_eq!(starts, vec![10.0, 10.5, 11.0]);
    }

    #[test]
    fn refuses_when_it_heard_too_little() {
        let lines = vec![line("Hold the line, love isn't always on time")];
        let heard = heard(&[("something", 3.0), ("else", 4.0)]);
        assert!(align(&lines, &heard).is_err());
    }

    #[test]
    fn groups_heard_words_into_lines() {
        let heard = heard(&[
            ("Hold", 10.0),
            ("the", 10.5),
            ("line.", 11.0),
            ("Love", 11.6),
            ("isn't", 12.0),
            ("always", 12.5),
            ("on", 13.0),
            ("time", 13.5),
            // A pause between verses.
            ("Oh", 25.0),
            ("-", 25.2),
            ("no", 25.5),
        ]);
        let lines = lines_from(&heard);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["Hold the line.", "Love isn't always on time", "", "Oh no"]);
        assert_eq!(lines[1].start, Some(11.6));
        assert_eq!(lines[1].end, Some(13.9));
        assert_eq!(lines[2].start, Some(13.9));
        assert_eq!(lines[3].words[1].start, 25.5);
        let back = crate::lyrics::parse(&crate::lyrics::to_lrc(&lines)).unwrap();
        assert_eq!(back[1].words.len(), 5);
        assert_eq!(back[1].text, "Love isn't always on time");
    }

    #[test]
    fn breaks_a_long_line() {
        let words: Vec<(&str, f64)> = (0..20).map(|i| ("singing", 1.0 + i as f64 * 0.5)).collect();
        let lines = lines_from(&heard(&words));
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| l.text.len() <= LINE_CHARS + 8));
    }

    #[test]
    fn writes_lyrics_that_read_back_word_timed() {
        let lines = vec![line("Hold the line")];
        let out = align(&lines, &heard(&[("hold", 1.0), ("the", 1.5), ("line", 2.0)])).unwrap();
        let back = crate::lyrics::parse(&crate::lyrics::to_lrc(&out)).unwrap();
        assert_eq!(back[0].words.len(), 3);
        assert_eq!(back[0].words[1].start, 1.5);
        assert_eq!(back[0].end, Some(2.4));
    }
}
