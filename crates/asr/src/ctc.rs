//! When each word is sung, from a CTC model's per-frame letter log-chances: the words, spelled by [`crate::roman`],
//! are laid along the frames by the most likely path (Viterbi over the CTC trellis). The network is behind
//! [`Emitter`], run in fixed windows, each by the first of several ways that takes it (an NPU, then the CPU).

use std::collections::HashMap;

/// 16 kHz: the rate every model here hears.
pub const RATE: f64 = crate::features::RATE as f64;

/// One way of running the network: over `window()` samples at a time, giving `frames * classes` log-chances,
/// frame by frame. A window shorter than `window()` (the sound's end) is padded with silence by the caller.
pub trait Emitter: Send + Sync {
    /// Samples read in one run; the same on every run.
    fn window(&self) -> usize;
    /// The letters and blank each frame scores.
    fn classes(&self) -> usize;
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

    fn at(&self, frame: usize, class: u32) -> f32 {
        self.rows[frame * self.classes + class as usize]
    }
}

/// The network's alphabet: which class each letter is, and which is the blank.
#[derive(Clone, Debug, PartialEq)]
pub struct Vocab {
    ids: HashMap<char, u32>,
    pub blank: u32,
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
        Vocab { ids, blank }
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
        crate::roman::spell(word).chars().filter_map(|c| self.ids.get(&c).copied()).collect()
    }
}

/// Runs `emitters` over `sound` window by window: for each, the first that doesn't refuse it. Frames that only
/// heard the silence padding the last window are dropped.
pub fn emissions(emitters: &[&dyn Emitter], sound: &[f32]) -> Result<Emissions, String> {
    let first = emitters.first().ok_or("no way to run the model")?;
    let (window, classes) = (first.window(), first.classes());
    if window == 0 || classes == 0 || emitters.iter().any(|e| e.window() != window || e.classes() != classes) {
        return Err("the model's ways of running disagree on its shapes".into());
    }
    let mut rows = Vec::new();
    let mut per = None;
    let mut padded = vec![0.0; window];
    for piece in sound.chunks(window) {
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
        let heard = (piece.len() * frames).div_ceil(window);
        rows.extend_from_slice(&out[..heard * classes]);
    }
    let step = per.map_or(0.0, |p| window as f64 / p as f64 / RATE);
    Ok(Emissions { classes, rows, step })
}

/// Where one letter was: frames `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// The most likely CTC path of `tokens` (none of them the blank) through `e`: each token's frames. Err when there
/// are fewer frames than the path needs (a frame a token, and one more between two the same).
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
    let label = |s: usize| if s % 2 == 0 { blank } else { tokens[s / 2] };
    // A state may be reached by skipping the blank before it when its letter differs from the one two back.
    let skip: Vec<bool> = (0..states).map(|s| s % 2 == 1 && s >= 3 && label(s) != label(s - 2)).collect();
    let mut score = vec![f32::NEG_INFINITY; states];
    let mut next = score.clone();
    // How each state was reached at each frame: 0 stayed, 1 from the state before, 2 skipped a blank.
    let mut came = vec![0u8; frames * states];
    score[0] = e.at(0, blank);
    score[1] = e.at(0, tokens[0]);
    for t in 1..frames {
        // States that can still reach the end (two a frame at most), and that the start can have reached.
        let low = (2 * n + 1).saturating_sub(2 * (frames - t));
        let high = (2 * t + 1).min(states - 1);
        next.fill(f32::NEG_INFINITY);
        let row = &mut came[t * states..][..states];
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
                row[s] = how;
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
            s -= came[t * states + s] as usize;
        }
    }
    Ok(spans)
}

/// Each word's (start, end) in seconds from its letters' spans in `e`; None for a word with no letter the model
/// knows. The words' letters are laid one after another, as one CTC path.
pub fn place(e: &Emissions, vocab: &Vocab, words: &[String]) -> Result<Vec<Option<(f64, f64)>>, String> {
    let spelled: Vec<Vec<u32>> = words.iter().map(|w| vocab.encode(w)).collect();
    let all: Vec<u32> = spelled.iter().flatten().copied().collect();
    let spans = trellis(e, &all, vocab.blank)?;
    let mut at = 0;
    Ok(spelled
        .iter()
        .map(|w| {
            if w.is_empty() {
                return None;
            }
            let (first, last) = (spans[at], spans[at + w.len() - 1]);
            at += w.len();
            Some((first.start as f64 * e.step, last.end as f64 * e.step))
        })
        .collect())
}

/// A CTC aligner: its alphabet and its ways of running, the first preferred (an NPU, then the CPU).
pub struct Aligner {
    pub vocab: Vocab,
    pub emitters: Vec<Box<dyn Emitter>>,
}

impl std::fmt::Debug for Aligner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.emitters.iter().map(|e| e.name()).collect();
        write!(f, "ctc::Aligner({})", names.join(", "))
    }
}

impl Aligner {
    /// Places `words` (as [`crate::aligner::words`] splits text) in 16 kHz mono `sound`.
    pub fn align(&self, sound: &[f32], words: &[String]) -> Result<Vec<Option<(f64, f64)>>, String> {
        if words.is_empty() || sound.is_empty() {
            return Ok(vec![None; words.len()]);
        }
        let ways: Vec<&dyn Emitter> = self.emitters.iter().map(|e| e.as_ref()).collect();
        place(&emissions(&ways, sound)?, &self.vocab, words)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn reads_vocabularies_as_objects_or_arrays() {
        let o = Vocab::from_json(br#"{"<pad>": 0, "</s>": 2, "a": 3, "|": 4, "B": 5}"#).unwrap();
        assert_eq!((o.blank, o.encode("ab")), (0, vec![3, 5]));
        let a = Vocab::from_json(br#"["-", "x", "<blank>", "y"]"#).unwrap();
        assert_eq!((a.blank, a.encode("yx")), (2, vec![3, 1]));
    }

    /// A model of two classes whose frames are 4 samples: class 1 where the sound is loud.
    struct Fake {
        refuse: bool,
        runs: std::sync::atomic::AtomicUsize,
    }

    impl Emitter for Fake {
        fn window(&self) -> usize {
            8
        }
        fn classes(&self) -> usize {
            2
        }
        fn run(&self, sound: &[f32]) -> Result<Vec<f32>, String> {
            self.runs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if self.refuse {
                return Err("refused".into());
            }
            assert_eq!(sound.len(), 8);
            Ok(sound.chunks(4).flat_map(|f| if f[0] > 0.5 { [LOW, 0.0] } else { [0.0, LOW] }).collect())
        }
        fn name(&self) -> &str {
            if self.refuse { "NPU" } else { "CPU" }
        }
    }

    #[test]
    fn windows_a_refused_run_falls_back_and_padding_is_dropped() {
        let npu = Fake { refuse: true, runs: Default::default() };
        let cpu = Fake { refuse: false, runs: Default::default() };
        // 20 samples: three windows, the last half padding; frames 0,1 | 2,3 | 4 (5 is padding).
        let mut sound = vec![0.0; 20];
        sound[8..12].fill(1.0);
        let e = emissions(&[&npu, &cpu], &sound).unwrap();
        assert_eq!(e.frames(), 5);
        assert!((e.step - 4.0 / RATE).abs() < 1e-12);
        assert_eq!(trellis(&e, &[1], 0).unwrap(), vec![Span { start: 2, end: 3 }]);
        let n = |f: &Fake| f.runs.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!((n(&npu), n(&cpu)), (3, 3));
        assert!(emissions(&[&npu], &sound).unwrap_err().contains("NPU: refused"));
    }
}
