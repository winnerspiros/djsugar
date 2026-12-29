//! When each word is sung, from a CTC model's per-frame letter log-chances: the words, spelled by [`crate::roman`],
//! are laid along the frames by the most likely path (Viterbi over the CTC trellis). The network is behind
//! [`Emitter`], run in fixed windows, each by the first of several ways that takes it (an NPU, then the CPU).

use std::collections::HashMap;

/// 16 kHz: the rate every model here hears.
pub const RATE: f64 = 16_000.0;

/// One way of running the network: over `window()` samples at a time, giving `frames * classes` log-chances,
/// frame by frame. A window shorter than `window()` (the sound's end) is padded with silence by the caller.
pub trait Emitter: Send + Sync {
    /// Samples read in one run; the same on every run.
    fn window(&self) -> usize;
    /// The letters and blank each frame scores.
    fn classes(&self) -> usize;
    /// Samples from one frame to the next (320 for wav2vec2's 20 ms). A window gives a few frames fewer than
    /// `window() / stride()` where the network reads more than one stride a frame, so the frame's length is this,
    /// not the window over its frames.
    fn stride(&self) -> usize;
    /// The log-chances for `sound`, exactly `window()` samples long.
    fn run(&self, sound: &[f32]) -> Result<Vec<f32>, String>;
    /// A name for the log ("NPU", "CPU").
    fn name(&self) -> &str;
}

/// Log-chances, frame by frame, and how long a frame is.
#[derive(Clone, Debug, PartialEq)]
pub struct Emissions {
    pub classes: usize,
    pub rows: Vec<f32>,
    /// Seconds a frame lasts.
    pub step: f64,
}

impl Emissions {
    pub fn frames(&self) -> usize {
        self.rows.len() / self.classes.max(1)
    }

    /// Frames `from..to` (in frames), as emissions of their own.
    pub fn slice(&self, from: usize, to: usize) -> Emissions {
        let (from, to) = (from.min(self.frames()), to.min(self.frames()));
        let rows = self.rows[from * self.classes..to.max(from) * self.classes].to_vec();
        Emissions { classes: self.classes, rows, step: self.step }
    }

    fn at(&self, frame: usize, class: u32) -> f32 {
        self.rows[frame * self.classes + class as usize]
    }
}

/// The network's alphabet: which class each letter is, and which is the blank.
#[derive(Clone, Debug, PartialEq)]
pub struct Vocab {
    ids: HashMap<char, u32>,
    pub blank: u32,
    /// How many classes a frame scores: every label, the blank and those left out included.
    pub classes: usize,
}

impl Vocab {
    /// From the labels in class order. The blank is `<blank>`, `<pad>` or `<b>`, else the first label. Labels
    /// longer than one letter (`<unk>`) are left out, and `|`, some models' word gap: words follow each other.
    pub fn new(labels: &[&str]) -> Self {
        let blank = labels.iter().position(|l| matches!(*l, "<blank>" | "<pad>" | "<b>")).unwrap_or(0) as u32;
        let mut ids = HashMap::new();
        for (i, l) in labels.iter().enumerate() {
            let mut cs = l.chars();
            if let (Some(c), None) = (cs.next(), cs.next())
                && i as u32 != blank
                && c != '|'
            {
                ids.entry(c.to_ascii_lowercase()).or_insert(i as u32);
            }
        }
        Vocab { ids, blank, classes: labels.len() }
    }

    /// From a model's vocabulary JSON: an object of label to class, or an array of labels in class order.
    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let mut labels: Vec<(u64, String)> = match v {
            serde_json::Value::Object(m) => {
                m.into_iter().filter_map(|(k, id)| Some((id.as_u64()?, k))).collect::<Vec<_>>()
            }
            serde_json::Value::Array(a) => {
                a.into_iter().enumerate().filter_map(|(i, l)| Some((i as u64, l.as_str()?.to_owned()))).collect()
            }
            _ => return Err("a vocabulary is an object or an array".into()),
        };
        labels.sort();
        let mut names = vec![String::new(); labels.last().map_or(0, |l| l.0 as usize + 1)];
        for (i, l) in labels {
            names[i as usize] = l;
        }
        Ok(Self::new(&names.iter().map(String::as_str).collect::<Vec<_>>()))
    }

    /// The classes of a word's letters, in [`crate::roman::spell`]'s spelling; letters not in the alphabet skipped.
    pub fn encode(&self, word: &str) -> Vec<u32> {
        self.encode_as(word, crate::roman::Han::Japanese)
    }

    /// [`Vocab::encode`] with the word's Han characters read as `han` says.
    pub fn encode_as(&self, word: &str, han: crate::roman::Han) -> Vec<u32> {
        crate::roman::spell_as(word, han).chars().filter_map(|c| self.ids.get(&c).copied()).collect()
    }
}

/// Runs `emitters` over `sound` in windows `hop` samples apart, each by the first that doesn't refuse it. A frame
/// comes from the window that heard most around it (the seam is mid-overlap: an edge frame hears one side only).
/// Frames that only heard the silence padding the last window are dropped. Stops with an Err once `going` says.
pub fn emissions(
    emitters: &[&dyn Emitter],
    sound: &[f32],
    hop: usize,
    going: &dyn Fn() -> bool,
) -> Result<Emissions, String> {
    let first = emitters.first().ok_or("no way to run the model")?;
    let (window, classes, stride) = (first.window(), first.classes(), first.stride());
    if window == 0
        || classes == 0
        || stride == 0
        || emitters.iter().any(|e| e.window() != window || e.classes() != classes || e.stride() != stride)
    {
        return Err("the model's ways of running disagree on its shapes".into());
    }
    if hop == 0 || hop > window || !hop.is_multiple_of(stride) {
        return Err(format!("windows {hop} samples apart don't fit {window}-sample windows of {stride}-sample frames"));
    }
    let hop_frames = hop / stride;
    let mut rows = Vec::new();
    let mut per = None;
    let mut padded = vec![0.0; window];
    let mut start = 0;
    loop {
        if !going() {
            return Err("stopped".into());
        }
        let piece = &sound[start.min(sound.len())..sound.len().min(start + window)];
        let input = if piece.len() == window {
            piece
        } else {
            padded[..piece.len()].copy_from_slice(piece);
            padded[piece.len()..].fill(0.0);
            &padded[..]
        };
        let mut why = Vec::new();
        let out = emitters.iter().find_map(|e| e.run(input).map_err(|w| why.push(format!("{}: {w}", e.name()))).ok());
        let out = out.ok_or_else(|| why.join("; "))?;
        if out.is_empty() || out.len() % classes != 0 || per.is_some_and(|p| p != out.len() / classes) {
            return Err("the model gave a window of another shape".into());
        }
        let frames = out.len() / classes;
        per = Some(frames);
        if frames < hop_frames {
            return Err(format!("{frames} frames a window can't cover windows {hop} samples apart"));
        }
        let lead = (frames - hop_frames).div_ceil(2);
        let last = start + window >= sound.len();
        let from = if start == 0 { 0 } else { lead };
        let to = if last { frames } else { lead + hop_frames };
        rows.extend_from_slice(&out[from * classes..to * classes]);
        if last {
            break;
        }
        start += hop;
    }
    rows.truncate(sound.len().div_ceil(stride) * classes);
    Ok(Emissions { classes, rows, step: stride as f64 / RATE })
}

/// The mean and spread of a whole song's samples: each window the network reads is scaled by these, not by its
/// own, as the model was taught (a window's own put the words of quiet and loud stretches apart).
pub fn level(song: &[f32]) -> (f32, f32) {
    if song.is_empty() {
        return (0.0, 1.0);
    }
    let n = song.len() as f64;
    let mean = song.iter().map(|&x| f64::from(x)).sum::<f64>() / n;
    let var = song.iter().map(|&x| (f64::from(x) - mean).powi(2)).sum::<f64>() / n;
    (mean as f32, var.sqrt() as f32)
}

/// The most memory a path through a song may take, in bytes: [`trellis`] keeps two bits a frame and state (a
/// state a letter and a blank between each two), so a 6-minute song of 4000 letters takes 36 MB.
pub const PATH_MEMORY: usize = 256 << 20;

/// Where one letter was: frames `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// The most likely CTC path of `tokens` (none of them the blank) through `e`: each token's frames. Err when there
/// are fewer frames than the path needs (a frame a token, and one more between two the same), or the path would
/// take more than [`PATH_MEMORY`] to find.
pub fn trellis(e: &Emissions, tokens: &[u32], blank: u32) -> Result<Vec<Span>, String> {
    let n = tokens.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    let frames = e.frames();
    let repeats = tokens.windows(2).filter(|w| w[0] == w[1]).count();
    if frames < n + repeats {
        return Err(format!("{frames} frames can't hold {n} letters"));
    }
    if tokens.iter().any(|&t| t == blank || t as usize >= e.classes) {
        return Err("a letter outside the model's classes".into());
    }
    // States: blank, t0, blank, t1, ..., t(n-1), blank.
    let states = 2 * n + 1;
    if frames * states / 4 > PATH_MEMORY {
        return Err(format!("{frames} frames of {n} letters take too much memory"));
    }
    let label = |s: usize| if s % 2 == 0 { blank } else { tokens[s / 2] };
    // A state may be reached by skipping the blank before it when its letter differs from the one two back.
    let skip: Vec<bool> = (0..states).map(|s| s % 2 == 1 && s >= 3 && label(s) != label(s - 2)).collect();
    let mut score = vec![f32::NEG_INFINITY; states];
    let mut next = score.clone();
    // How each state was reached at each frame: 0 stayed, 1 from the state before, 2 skipped a blank; two bits
    // each, four to a byte, so a whole song's path fits in tens of megabytes.
    let mut came = vec![0u8; (frames * states).div_ceil(4)];
    score[0] = e.at(0, blank);
    score[1] = e.at(0, tokens[0]);
    for t in 1..frames {
        // States that can still reach the end (two a frame at most), and that the start can have reached.
        let low = (2 * n + 1).saturating_sub(2 * (frames - t));
        let high = (2 * t + 1).min(states - 1);
        next.fill(f32::NEG_INFINITY);
        for s in low..=high {
            let (mut best, mut how) = (score[s], 0u8);
            if s >= 1 && score[s - 1] > best {
                (best, how) = (score[s - 1], 1);
            }
            if skip[s] && score[s - 2] > best {
                (best, how) = (score[s - 2], 2);
            }
            if best > f32::NEG_INFINITY {
                next[s] = best + e.at(t, label(s));
                let at = t * states + s;
                came[at / 4] |= how << (at % 4 * 2);
            }
        }
        std::mem::swap(&mut score, &mut next);
    }
    let mut s = if score[states - 1] >= score[states - 2] { states - 1 } else { states - 2 };
    if score[s] == f32::NEG_INFINITY {
        return Err("no path holds the letters".into());
    }
    let mut spans = vec![Span { start: usize::MAX, end: 0 }; n];
    for t in (0..frames).rev() {
        if s % 2 == 1 {
            let sp = &mut spans[s / 2];
            sp.start = t;
            sp.end = sp.end.max(t + 1);
        }
        if t > 0 {
            let at = t * states + s;
            s -= ((came[at / 4] >> (at % 4 * 2)) & 3) as usize;
        }
    }
    Ok(spans)
}

/// Each word's (start, end) in seconds from its letters' spans in `e`; None for a word with no letter the model
/// knows. The words' letters are laid one after another, as one CTC path; Han read as the song's language says.
pub fn place(e: &Emissions, vocab: &Vocab, words: &[String]) -> Result<Vec<Option<(f64, f64)>>, String> {
    Ok(place_sure(e, vocab, words)?.into_iter().map(|w| w.map(|(s, t, _)| (s, t))).collect())
}

/// A word's (start, end) in seconds and how sure the model is of it, 0 to 1 ([`place_sure`]).
pub type Sure = (f64, f64, f32);

/// [`place`] with how sure the model is of each word where it was laid, 0 to 1: the mean over its letters of how
/// likely the letter is at its likeliest frame against that frame's likeliest class. A forced path lays every
/// letter somewhere; a letter sung is the frame's best (1), one laid where something else is heard scores low.
pub fn place_sure(e: &Emissions, vocab: &Vocab, words: &[String]) -> Result<Vec<Option<Sure>>, String> {
    let han = crate::roman::Han::of(&words.concat());
    let spelled: Vec<Vec<u32>> = words.iter().map(|w| vocab.encode_as(w, han)).collect();
    let all: Vec<u32> = spelled.iter().flatten().copied().collect();
    let spans = trellis(e, &all, vocab.blank)?;
    let letter_sure = |sp: Span, token: u32| {
        (sp.start..sp.end.min(e.frames()))
            .map(|t| {
                let row = &e.rows[t * e.classes..(t + 1) * e.classes];
                let best = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                (e.at(t, token) - best).exp()
            })
            .fold(0.0f32, f32::max)
    };
    let mut at = 0;
    Ok(spelled
        .iter()
        .map(|w| {
            if w.is_empty() {
                return None;
            }
            let (first, last) = (spans[at], spans[at + w.len() - 1]);
            let sure =
                w.iter().enumerate().map(|(i, &tok)| letter_sure(spans[at + i], tok)).sum::<f32>() / w.len() as f32;
            at += w.len();
            Some((first.start as f64 * e.step, last.end as f64 * e.step, sure))
        })
        .collect())
}

/// Dice share (0..1) of letter triples, with repeats, between the model's likeliest letters and `words`', folded
/// to how they sound (`fold`: "gh"->"g", "q"->"k", "zh"->"sh"); a forced path lays any words somewhere, so
/// this tells another song's. Partial lyrics count their triples found among those heard, at half weight.
pub fn heard_share(e: &Emissions, vocab: &Vocab, words: &[String]) -> f64 {
    let han = crate::roman::Han::of(&words.concat());
    let letter: HashMap<u32, char> = vocab.ids.iter().map(|(&c, &i)| (i, c)).collect();
    let written: String =
        words.iter().flat_map(|w| vocab.encode_as(w, han)).filter_map(|i| letter.get(&i).copied()).collect();
    let mut heard = String::new();
    let mut last = vocab.blank;
    for t in 0..e.frames() {
        let row = &e.rows[t * e.classes..(t + 1) * e.classes];
        let best = row.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(vocab.blank, |(i, _)| i as u32);
        if best != last && best != vocab.blank {
            heard.extend(letter.get(&best));
        }
        last = best;
    }
    likeness(&fold(&heard), &fold(&written))
}

/// The fewest letter triples lyrics must have for how much of them is heard to count ([`heard_share`]): fewer
/// are found in any song's letters by chance.
const PART_LEAST: usize = 40;

/// [`heard_share`] of letters as given (folded by it).
fn likeness(heard: &[char], written: &[char]) -> f64 {
    let triples = |l: &[char]| {
        let mut m: HashMap<[char; 3], usize> = HashMap::new();
        for w in l.windows(3) {
            *m.entry([w[0], w[1], w[2]]).or_default() += 1;
        }
        m
    };
    let (a, b) = (triples(heard), triples(written));
    let (na, nb): (usize, usize) = (a.values().sum(), b.values().sum());
    if na + nb == 0 {
        return 0.0;
    }
    let common: usize = a.iter().map(|(k, n)| (*n).min(b.get(k).copied().unwrap_or(0))).sum();
    let dice = 2.0 * common as f64 / (na + nb) as f64;
    // Lyrics well short of what is sung: how much of them is heard, at half weight.
    let part = if nb >= PART_LEAST && nb * 2 < na { common as f64 / nb as f64 / 2.0 } else { 0.0 };
    dice.max(part)
}

/// Letters as they sound, for telling which lyrics are sung: voiced and unvoiced alike (b p, d t, g k q c, v f w,
/// z s), y as i, every h dropped ("kh", "gh", "sh", "ch" and a breath alike) and a letter said twice once.
/// Romanisations of one tongue differ most in just these, and an aligner hears them least apart.
fn fold(s: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'b' => 'p',
            'd' => 't',
            'g' | 'q' | 'c' => 'k',
            'v' | 'w' => 'f',
            'z' => 's',
            'y' | 'j' => 'i',
            'h' | '\'' => continue,
            c if c.is_alphabetic() => c,
            _ => continue,
        };
        if out.last() != Some(&c) {
            out.push(c);
        }
    }
    out
}

/// A CTC aligner: its alphabet and its ways of running, the first preferred (an NPU, a GPU, then the CPU), and how far
/// apart its windows are.
pub struct Aligner {
    pub vocab: Vocab,
    pub emitters: Vec<Box<dyn Emitter>>,
    pub hop: usize,
    /// How many seconds late the part in use hears a line's first letter, as its training measured; 0 if not told.
    pub late: f64,
}

impl std::fmt::Debug for Aligner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.emitters.iter().map(|e| e.name()).collect();
        write!(f, "ctc::Aligner({}, onsets {} s earlier)", names.join(", "), self.late)
    }
}

impl Aligner {
    /// The backends it runs on, by name, the first tried first.
    pub fn chips(&self) -> Vec<&str> {
        self.emitters.iter().map(|e| e.name()).collect()
    }

    /// The log-chances of 16 kHz mono `sound`, scaled by its song's `level` ([`level`]) first; `going` as for
    /// [`emissions`].
    pub fn emissions(&self, sound: &[f32], level: (f32, f32), going: &dyn Fn() -> bool) -> Result<Emissions, String> {
        let (mean, spread) = level;
        let scaled: Vec<f32> = sound.iter().map(|&x| (x - mean) / (spread + 1e-5)).collect();
        let ways: Vec<&dyn Emitter> = self.emitters.iter().map(|e| e.as_ref()).collect();
        emissions(&ways, &scaled, self.hop, going)
    }

    /// Places `words` (the lyrics' written words) in 16 kHz mono `sound` of a song at `level`.
    pub fn align(&self, sound: &[f32], words: &[String], level: (f32, f32)) -> Result<Vec<Option<(f64, f64)>>, String> {
        if words.is_empty() || sound.is_empty() {
            return Ok(vec![None; words.len()]);
        }
        Ok(self.early(place(&self.emissions(sound, level, &|| true)?, &self.vocab, words)?))
    }

    /// `times` moved [`Aligner::late`] earlier, none before the start.
    pub fn early(&self, times: Vec<Option<(f64, f64)>>) -> Vec<Option<(f64, f64)>> {
        let at = |t: f64| (t - self.late).max(0.0);
        times.into_iter().map(|t| t.map(|(s, e)| (at(s), at(e)))).collect()
    }
}

/// The seconds a part hears onsets late, from `<part>.onset.json` beside it (its training's `{"*": seconds}`, the
/// median over every language's lines): 0 without one, as a file for another part never fits this one.
pub fn late(dir: &std::path::Path, part: &str) -> f64 {
    std::fs::read(dir.join(format!("{part}.onset.json")))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("*").and_then(serde_json::Value::as_f64))
        .filter(|s| s.is_finite() && s.abs() < 2.0)
        .unwrap_or(0.0)
}

/// DJ Sugar's own aligner (MMS8 narrowed, 28 letters, 75 ms per 10 s on a v73 NPU; its CPU part is the same model in
/// int8, and Hexagons not yet rebuilt keep xlsr6fe128b with the same letters): its files (`ctc.onnx` + `ctc.bin`
/// NPU, `ctc.tflite` GPU, `ctc.rten` CPU, `ctc.json` letters), 10 s read at once, 20 ms frames.
pub const NAME: &str = "ctc";
pub const WINDOW: usize = 160_000;
pub const STRIDE: usize = 320;
/// Each window keeps its middle frames, 25 to 475 of 499: as well timed as 7 s apart, a fifth fewer windows a song.
pub const HOP: usize = 144_000;

/// Log-chances, whatever the network gave: raw scores or log-chances already, which this leaves as they are.
pub fn log_softmax(row: &mut [f32]) {
    let top = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = row.iter().map(|&x| (x - top).exp()).sum();
    let norm = top + sum.ln();
    row.iter_mut().for_each(|x| *x -= norm);
}

/// The network opened on one backend of [`djsugar_infer`].
#[derive(Debug)]
pub struct Part {
    session: Box<dyn djsugar_infer::Session>,
    classes: usize,
}

impl Emitter for Part {
    fn window(&self) -> usize {
        WINDOW
    }

    fn classes(&self) -> usize {
        self.classes
    }

    fn stride(&self) -> usize {
        STRIDE
    }

    fn run(&self, sound: &[f32]) -> Result<Vec<f32>, String> {
        let mut out = self.session.run(&[(&[1, WINDOW], sound)])?.into_iter().next().ok_or("the model gave nothing")?;
        if out.is_empty() || out.len() % self.classes != 0 {
            return Err(format!("the model gave {} scores, not frames of {}", out.len(), self.classes));
        }
        out.chunks_exact_mut(self.classes).for_each(log_softmax);
        Ok(out)
    }

    fn name(&self) -> &str {
        self.session.kind().name()
    }
}

/// The aligner from `dir`: its letters from `ctc.json` and its network on the first of `backends` that opens it
/// and reads a window of silence into frames of as many classes, all numbers (the backend kept is remembered in `dir`).
pub fn load(dir: &std::path::Path, backends: &[Box<dyn djsugar_infer::Backend>]) -> Result<Aligner, String> {
    load_told(dir, backends).map(|(al, _)| al)
}

/// [`load`], with each backend that refused before the one kept and why, for the log.
pub fn load_told(
    dir: &std::path::Path,
    backends: &[Box<dyn djsugar_infer::Backend>],
) -> Result<(Aligner, Vec<String>), String> {
    let vocab = std::fs::read(dir.join(format!("{NAME}.json"))).map_err(|e| format!("{NAME}.json: {e}"))?;
    let vocab = Vocab::from_json(&vocab)?;
    let classes = vocab.classes;
    let spec = djsugar_infer::Spec { name: NAME.into(), inputs: vec![vec![1, WINDOW]] };
    let device = dir.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let picks = djsugar_infer::Picks::new(dir.join("picks"), &device);
    let check = |s: &dyn djsugar_infer::Session| {
        let out = s.run(&[(&[1, WINDOW], &vec![0.0; WINDOW])])?;
        match out.first() {
            Some(o) if !o.is_empty() && o.len() % classes == 0 && o.iter().all(|x| x.is_finite()) => Ok(()),
            _ => Err(format!("it does not score {classes} classes a frame in numbers")),
        }
    };
    let opened = djsugar_infer::open(&spec, dir, backends, Some(&picks), &check)?;
    let late = late(dir, &opened.session.kind().file(NAME));
    let refused = opened.refused.iter().map(|(k, e)| format!("{k}: {e}")).collect();
    let part = Part { session: opened.session, classes };
    Ok((Aligner { vocab, emitters: vec![Box::new(part)], hop: HOP, late }, refused))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn georgian_words_reach_the_model_as_its_own_letters() {
        // The shipped model's letters (ctc.json): Latin a-z and ', no Mkhedruli. Georgian lyrics are spelled in
        // them first; a letter left out would leave the model nothing to hear.
        let labels = [
            "-", "a", "i", "e", "n", "o", "u", "t", "s", "r", "m", "k", "l", "d", "g", "h", "y", "b", "p", "w", "c",
            "v", "j", "z", "f", "'", "q", "x",
        ];
        let vocab = Vocab::new(&labels);
        let blank = vocab.blank;
        let han = crate::roman::Han::of("");
        for line in ["ბევრი რამ წარსულს ჩაბარდა", "თითქოს ყოველთვის მიყვარდი", "ნანა"]
        {
            for word in line.split_whitespace() {
                let ids = vocab.encode_as(word, han);
                assert!(ids.len() >= word.chars().count() && !ids.contains(&blank), "{word}: {ids:?}");
            }
        }
        let letter: HashMap<u32, char> = vocab.ids.iter().map(|(&c, &i)| (i, c)).collect();
        let nana: String = vocab.encode_as("ნანა", han).iter().map(|i| letter[i]).collect();
        assert_eq!(nana, "nana");
    }

    #[test]
    fn the_words_heard_are_held_against_the_lyrics() {
        let vocab = Vocab::new(&["<pad>", "a", "b", "c", "d", "e"]);
        // Frames heard as "abcde", a blank between each two.
        let mut rows = Vec::new();
        for c in [1, 0, 2, 0, 3, 0, 4, 0, 5] {
            let mut r = vec![-9.0f32; 6];
            r[c] = 0.0;
            rows.extend(r);
        }
        let e = Emissions { classes: 6, rows, step: 0.02 };
        assert!((heard_share(&e, &vocab, &["abc".into(), "de".into()]) - 1.0).abs() < 1e-9);
        assert_eq!(heard_share(&e, &vocab, &["edcba".into()]), 0.0);
    }

    #[test]
    fn a_romanised_song_is_heard_however_it_is_spelt() {
        let f = |s: &str| fold(s);
        // Georgian as the romaniser spells it, against how a model trained on other tongues hears it sung.
        let written = "shen chemi gulis vardi khar da me shentan var ghamit gatenebamde";
        let heard = "sen cemi gulis wardi kar ta me sentan war gamit katenepamte";
        let plain = |a: &str, b: &str| {
            let (a, b): (Vec<char>, Vec<char>) =
                (a.chars().filter(|c| c.is_alphabetic()).collect(), b.chars().filter(|c| c.is_alphabetic()).collect());
            likeness(&a, &b)
        };
        assert!(plain(heard, written) < 0.5, "spelt apart, few triples agree: {}", plain(heard, written));
        assert!(likeness(&f(heard), &f(written)) > 0.9, "{}", likeness(&f(heard), &f(written)));
        assert_eq!(f("Ghamarjoba!"), f("gamarjopa"));
        // Another song's words stay far apart folded too.
        let other = "ra lamazia es ghame mtvare anatebs zghvas tsqnarad";
        assert!(likeness(&f(heard), &f(other)) < 0.15, "{}", likeness(&f(heard), &f(other)));
    }

    #[test]
    fn part_of_the_lyrics_sung_counts_where_its_share_of_the_song_would_not() {
        let verse = "chven qvela vedzebt siqvaruls asea adamiani martooba ar mashinebs da shen tu chemtan ikneba";
        let song: String =
            [verse, " la la la oh oh ", verse, " sxva sitqvebi aq ", verse, " da kidev bevri sxva ", verse].concat();
        let (heard, part) = (fold(&song), fold(verse));
        let dice = {
            let p = part.len() - 2;
            2.0 * p as f64 / (p + heard.len() - 2) as f64
        };
        assert!(dice < 0.5, "the verse alone is a small share of all sung: {dice}");
        assert!(likeness(&heard, &part) >= 0.45, "{}", likeness(&heard, &part));
        // Too short to tell from chance: its share of the song is all there is.
        let line = fold("chven qvela");
        assert!(likeness(&heard, &line) < 0.1);
        // Lyrics of another song are not heard, short or long.
        let other = fold("ra lamazia es ghame mtvare anatebs zghvas tsqnarad da me shen gelodebi aq kvlav");
        assert!(likeness(&heard, &other) < 0.15, "{}", likeness(&heard, &other));
    }

    const LOW: f32 = -20.0;

    /// Emissions where `best[t]` scores 0 at frame t and every other class [`LOW`].
    fn sure(classes: usize, best: &[u32]) -> Emissions {
        let mut rows = vec![LOW; best.len() * classes];
        for (t, &b) in best.iter().enumerate() {
            rows[t * classes + b as usize] = 0.0;
        }
        Emissions { classes, rows, step: 0.02 }
    }

    #[test]
    fn lays_each_letter_on_the_frames_that_hear_it() {
        // 0 blank, 1 a, 2 b.
        let e = sure(3, &[0, 1, 1, 0, 0, 2, 2, 2, 0]);
        let spans = trellis(&e, &[1, 2], 0).unwrap();
        assert_eq!(spans, vec![Span { start: 1, end: 3 }, Span { start: 5, end: 8 }]);
    }

    #[test]
    fn a_doubled_letter_needs_a_blank_between() {
        // "aa": the frames say a a _ a, so the first a is 0..2 and the second 3..4.
        let e = sure(2, &[1, 1, 0, 1]);
        assert_eq!(trellis(&e, &[1, 1], 0).unwrap(), vec![Span { start: 0, end: 2 }, Span { start: 3, end: 4 }]);
        // Two frames can't hold it.
        assert!(trellis(&sure(2, &[1, 1]), &[1, 1], 0).is_err());
    }

    #[test]
    fn letters_fill_every_frame_when_there_is_no_room_for_blanks() {
        let e = sure(4, &[0, 0, 0]);
        assert_eq!(
            trellis(&e, &[1, 2, 3], 0).unwrap(),
            vec![Span { start: 0, end: 1 }, Span { start: 1, end: 2 }, Span { start: 2, end: 3 }]
        );
    }

    #[test]
    fn the_path_follows_the_better_scores_not_the_first_letter() {
        // The trellis must pick the c at frame 4 over the weaker one at frame 1.
        let mut e = sure(4, &[0, 0, 0, 0, 3, 0]);
        e.rows[4 + 3] = -1.0;
        let spans = trellis(&e, &[3], 0).unwrap();
        assert_eq!(spans, vec![Span { start: 4, end: 5 }]);
    }

    #[test]
    fn places_words_in_seconds_and_skips_words_without_letters() {
        let v = Vocab::new(&["<blank>", "a", "b", "c"]);
        // 20 ms frames: "ab" at frames 1..4, "c" at 6..7.
        let e = sure(4, &[0, 1, 2, 2, 0, 0, 3, 0]);
        let words: Vec<String> = ["AB", "!!", "c"].map(String::from).to_vec();
        let got = place(&e, &v, &words).unwrap();
        let near = |a: Option<(f64, f64)>, b: (f64, f64)| {
            let a = a.unwrap();
            (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
        };
        assert!(near(got[0], (0.02, 0.08)), "{got:?}");
        assert_eq!(got[1], None);
        assert!(near(got[2], (0.12, 0.14)), "{got:?}");
    }

    #[test]
    fn a_word_laid_where_other_letters_are_heard_is_not_sure() {
        let v = Vocab::new(&["<blank>", "a", "b", "c"]);
        // "ab" sung at frames 1..4; "c" is forced onto frames that hear only "a" and the blank.
        let e = sure(4, &[0, 1, 2, 2, 0, 1, 1, 0]);
        let words: Vec<String> = ["ab", "c"].map(String::from).to_vec();
        let got = place_sure(&e, &v, &words).unwrap();
        let (heard, forced) = (got[0].unwrap().2, got[1].unwrap().2);
        assert!(heard > 0.99, "{got:?}");
        assert!(forced < 0.01, "{got:?}");
    }

    #[test]
    fn chinese_words_are_placed_by_their_pinyin() {
        let v = Vocab::new(&["<blank>", "w", "o", "a", "i"]);
        // "wo" at frames 1..3, "ai" at 4..6.
        let e = sure(5, &[0, 1, 2, 0, 3, 4, 0]);
        let words: Vec<String> = ["我", "爱"].map(String::from).to_vec();
        let got = place(&e, &v, &words).unwrap();
        let starts: Vec<Option<f64>> = got.iter().map(|t| t.map(|t| (t.0 * 50.0).round())).collect();
        assert_eq!(starts, [Some(1.0), Some(4.0)], "{got:?}");
    }

    #[test]
    fn reads_vocabularies_as_objects_or_arrays() {
        let o = Vocab::from_json(br#"{"<pad>": 0, "</s>": 2, "a": 3, "|": 4, "B": 5}"#).unwrap();
        assert_eq!((o.blank, o.encode("ab")), (0, vec![3, 5]));
        let a = Vocab::from_json(br#"["-", "x", "<blank>", "y"]"#).unwrap();
        assert_eq!((a.blank, a.encode("yx")), (2, vec![3, 1]));
    }

    /// A model of two classes over `window` samples, a frame every `stride` and `frames` of them: class 1 where the
    /// sound is loud, or ([`Fake::echo`]) each frame's first sample and its place in the window.
    struct Fake {
        refuse: bool,
        echo: bool,
        window: usize,
        stride: usize,
        frames: usize,
        runs: std::sync::atomic::AtomicUsize,
    }

    impl Fake {
        fn new(refuse: bool) -> Self {
            Fake { refuse, echo: false, window: 8, stride: 4, frames: 2, runs: Default::default() }
        }

        fn echo(window: usize, stride: usize, frames: usize) -> Self {
            Fake { refuse: false, echo: true, window, stride, frames, runs: Default::default() }
        }
    }

    impl Emitter for Fake {
        fn window(&self) -> usize {
            self.window
        }
        fn classes(&self) -> usize {
            2
        }
        fn stride(&self) -> usize {
            self.stride
        }
        fn run(&self, sound: &[f32]) -> Result<Vec<f32>, String> {
            self.runs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if self.refuse {
                return Err("refused".into());
            }
            assert_eq!(sound.len(), self.window);
            let frame = |f: usize| sound[f * self.stride];
            Ok((0..self.frames)
                .flat_map(|f| match (self.echo, frame(f) > 0.5) {
                    (true, _) => [frame(f), f as f32],
                    (false, true) => [LOW, 0.0],
                    (false, false) => [0.0, LOW],
                })
                .collect())
        }
        fn name(&self) -> &str {
            if self.refuse { "NPU" } else { "CPU" }
        }
    }

    #[test]
    fn windows_a_refused_run_falls_back_and_padding_is_dropped() {
        let npu = Fake::new(true);
        let cpu = Fake::new(false);
        // 20 samples: three windows, the last half padding; frames 0,1 | 2,3 | 4 (5 is padding).
        let mut sound = vec![0.0; 20];
        sound[8..12].fill(1.0);
        let e = emissions(&[&npu, &cpu], &sound, 8, &|| true).unwrap();
        assert_eq!(e.frames(), 5);
        assert!((e.step - 4.0 / RATE).abs() < 1e-12);
        assert_eq!(trellis(&e, &[1], 0).unwrap(), vec![Span { start: 2, end: 3 }]);
        let n = |f: &Fake| f.runs.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!((n(&npu), n(&cpu)), (3, 3));
        assert!(emissions(&[&npu], &sound, 8, &|| true).unwrap_err().contains("NPU: refused"));
    }

    #[test]
    fn scoring_stops_at_the_next_window_once_told_to() {
        // A long song's windows: told to stop after the first, no second one is run.
        let cpu = Fake::new(false);
        let runs = || cpu.runs.load(std::sync::atomic::Ordering::Relaxed);
        let sound = vec![0.0; 8 * 100];
        assert!(emissions(&[&cpu], &sound, 8, &|| runs() < 1).is_err());
        assert_eq!(runs(), 1);
    }

    #[test]
    fn overlapping_windows_give_each_frame_from_the_window_that_heard_most_around_it() {
        // Windows of 8 samples, 4 apart, 4 frames of 2 samples each: a window keeps its middle two frames, the
        // first its start and the last its end. Every frame of the sound comes once, in order.
        let fake = Fake::echo(8, 2, 4);
        let sound: Vec<f32> = (0..20).map(|i| i as f32).collect();
        let e = emissions(&[&fake], &sound, 4, &|| true).unwrap();
        let heard: Vec<f32> = e.rows.chunks(2).map(|f| f[0]).collect();
        let place: Vec<f32> = e.rows.chunks(2).map(|f| f[1]).collect();
        assert_eq!(heard, (0..10).map(|f| (2 * f) as f32).collect::<Vec<_>>());
        assert_eq!(place, [0.0, 1.0, 2.0, 1.0, 2.0, 1.0, 2.0, 1.0, 2.0, 3.0]);
        assert!(emissions(&[&fake], &sound, 3, &|| true).is_err(), "a hop between frames");
    }

    #[test]
    fn the_shipped_windows_are_9_s_apart_and_each_keeps_frames_25_to_475() {
        // 499 frames a window: the first keeps 0..475, the middle ones 25..475 and the last 25..499.
        let fake = Fake::echo(WINDOW, STRIDE, 499);
        let sound: Vec<f32> = (0..3 * HOP + WINDOW).map(|i| (i / STRIDE) as f32).collect();
        let e = emissions(&[&fake], &sound, HOP, &|| true).unwrap();
        let place: Vec<f32> = e.rows.chunks(2).map(|f| f[1]).collect();
        let hop = HOP / STRIDE;
        assert_eq!(hop, 450);
        assert_eq!(place.len(), 475 + 2 * hop + 474);
        assert_eq!((place[0], place[474], place[475], place[475 + hop - 1]), (0.0, 474.0, 25.0, 474.0));
        assert_eq!(place[place.len() - 1], 498.0);
    }

    #[test]
    fn a_frame_lasts_the_models_stride_not_the_window_over_its_frames() {
        // As wav2vec2: 160000 samples give 499 frames of 320, not 500. Here 8 samples give 3 frames of 2.
        let fake = Fake::echo(8, 2, 3);
        let e = emissions(&[&fake], &[0.0; 8], 6, &|| true).unwrap();
        assert!((e.step - 2.0 / RATE).abs() < 1e-12, "{}", e.step);
    }

    #[test]
    fn every_window_is_scaled_by_the_whole_songs_level() {
        let song: Vec<f32> = [1.0f32, 3.0].repeat(8);
        let (mean, spread) = level(&song);
        assert!((mean - 2.0).abs() < 1e-6 && (spread - 1.0).abs() < 1e-6);
        let al = Aligner {
            vocab: Vocab::new(&["-", "a"]),
            emitters: vec![Box::new(Fake::echo(4, 2, 2))],
            hop: 4,
            late: 0.0,
        };
        // A piece of the song that is all 3s: scaled by the song, it reads 1 everywhere, not 0 as its own would.
        let e = al.emissions(&[3.0; 8], (mean, spread), &|| true).unwrap();
        assert!(e.rows.chunks(2).all(|f| (f[0] - 1.0).abs() < 1e-3), "{:?}", e.rows);
    }

    #[test]
    fn a_slice_keeps_its_frames_and_their_length() {
        let e = sure(2, &[0, 1, 1, 0]);
        let s = e.slice(1, 3);
        assert_eq!((s.frames(), s.step), (2, e.step));
        assert_eq!(trellis(&s, &[1], 0).unwrap(), vec![Span { start: 0, end: 2 }]);
        assert_eq!(e.slice(3, 9).frames(), 1);
    }

    #[test]
    fn scores_become_log_chances_and_log_chances_stay() {
        let mut row = [1.0f32, 2.0, 3.0];
        log_softmax(&mut row);
        let total: f32 = row.iter().map(|x| x.exp()).sum();
        assert!((total - 1.0).abs() < 1e-6);
        let once = row;
        log_softmax(&mut row);
        assert!(row.iter().zip(once).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    /// The shipped model through rten on the CPU, where `DJSUGAR_CTC` names a folder with `ctc.rten`, `ctc.json`
    /// and a window `ref.in` with ONNX Runtime's log-chances for it, `ref.out`.
    #[test]
    fn the_shipped_model_reads_as_onnx_runtime_does() {
        let Some(dir) = std::env::var_os("DJSUGAR_CTC").map(std::path::PathBuf::from) else { return };
        let floats = |name: &str| -> Vec<f32> {
            std::fs::read(dir.join(name)).unwrap().as_chunks::<4>().0.iter().map(|&b| f32::from_le_bytes(b)).collect()
        };
        let backends: Vec<Box<dyn djsugar_infer::Backend>> = vec![Box::new(djsugar_infer::rten::Rten)];
        let al = load(&dir, &backends).unwrap();
        assert_eq!(al.vocab.classes, 28);
        let (sound, want) = (floats("ref.in"), floats("ref.out"));
        let at = std::time::Instant::now();
        let got = al.emitters[0].run(&sound).unwrap();
        eprintln!("rten: one window in {} ms", at.elapsed().as_millis());
        assert_eq!(got.len(), want.len());
        let best = |r: &[f32]| r.iter().enumerate().fold(0, |b, (i, &x)| if x > r[b] { i } else { b });
        let same = got.chunks(28).zip(want.chunks(28)).filter(|(a, b)| best(a) == best(b)).count();
        let worst = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        eprintln!("rten vs ORT: {same}/{} frames agree, worst {worst}", got.len() / 28);
        assert!(same * 100 >= got.len() / 28 * 98, "{same}");
    }

    #[test]
    fn a_part_told_late_moves_its_times_earlier() {
        let dir = std::env::temp_dir().join(format!("ctc-late-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ctc.onnx.onset.json"), br#"{"*": 0.16, "ru": 0.38}"#).unwrap();
        assert_eq!((late(&dir, "ctc.onnx"), late(&dir, "ctc.rten")), (0.16, 0.0));
        let al = Aligner { vocab: Vocab::new(&["-", "a"]), emitters: Vec::new(), hop: 4, late: 0.5 };
        assert_eq!(
            al.early(vec![Some((0.2, 1.0)), None, Some((2.0, 3.0))]),
            [Some((0.0, 0.5)), None, Some((1.5, 2.5))]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
